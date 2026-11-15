// Search for Jellyfin servers on the local network.
//
// Jellyfin's discovery protocol: we broadcast "who is JellyfinServer?" over UDP
// on port 7359; each server replies with a small JSON (its name, its address).
// Nothing leaves the local network: broadcasts do not cross routers.
package app.lantern.tv.jellyfin

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.NetworkInterface
import java.net.SocketTimeoutException

private const val PORT = 7359
private const val QUESTION = "who is JellyfinServer?"

/** A server that replied. */
data class FoundServer(val name: String, /** "http://192.168.1.10:8096" */ val address: String)

@Serializable
private data class Answer(val address: String = "", val id: String = "", val name: String = "")

/** Broadcast addresses of the active network interfaces, plus the general one. */
private fun broadcastAddresses(): List<InetAddress> {
    val out = mutableListOf(InetAddress.getByName("255.255.255.255"))
    runCatching {
        for (nic in NetworkInterface.getNetworkInterfaces()) {
            if (!nic.isUp || nic.isLoopback) continue
            nic.interfaceAddresses.mapNotNull { it.broadcast }.filterNot { it in out }.forEach { out += it }
        }
    }
    return out
}

/** Queries the local network and waits for replies for `waitMs`. */
suspend fun discoverServers(waitMs: Int = 1500): List<FoundServer> = withContext(Dispatchers.IO) {
    val found = LinkedHashMap<String, FoundServer>()
    runCatching {
        DatagramSocket().use { socket ->
            socket.broadcast = true
            val question = QUESTION.toByteArray()
            for (ip in broadcastAddresses()) {
                runCatching { socket.send(DatagramPacket(question, question.size, ip, PORT)) }
            }
            val end = System.currentTimeMillis() + waitMs
            val buf = ByteArray(2048)
            while (true) {
                val left = (end - System.currentTimeMillis()).toInt()
                if (left <= 0) break
                socket.soTimeout = left
                val packet = DatagramPacket(buf, buf.size)
                try {
                    socket.receive(packet)
                } catch (e: SocketTimeoutException) {
                    break
                }
                val answer = runCatching {
                    JSON.decodeFromString<Answer>(String(packet.data, 0, packet.length))
                }.getOrNull() ?: continue
                // address advertised by the server; failing that, the one the reply came from
                val address = if (answer.address.startsWith("http")) {
                    answer.address.trimEnd('/')
                } else {
                    "http://${packet.address.hostAddress}:8096"
                }
                found.getOrPut(answer.id.ifEmpty { address }) {
                    FoundServer(answer.name.ifEmpty { "Jellyfin" }, address)
                }
            }
        }
    }
    found.values.toList()
}
