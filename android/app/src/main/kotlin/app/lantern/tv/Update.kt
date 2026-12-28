// Looks for a newer release of Lantern on GitHub, as src/update.rs on the desktop, then
// downloads its APK, checks it against the published SHA-256 and hands it to the system's
// installer. A release without these files only sends the user to its page.
package app.lantern.tv

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.FileProvider
import app.lantern.tv.jellyfin.BodyTooLargeException
import app.lantern.tv.jellyfin.bounded
import app.lantern.tv.jellyfin.http
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

private const val LATEST = "https://api.github.com/repos/Sebastien-Moraz/Lantern/releases/latest"

/** Files of a release (see the release workflow). */
private const val APK_NAME = "Lantern-tv.apk"
private const val CHECKSUMS_NAME = "SHA256SUMS.txt"

private const val MAX_APK = 250L * 1024 * 1024
private const val MAX_CHECKSUMS = 64L * 1024

/** GitHub's description of a release (its notes, and a few files). */
private const val MAX_RELEASE = 2L * 1024 * 1024

/** An APK left in the cache for longer than this is of no use any more. */
private const val STALE_AFTER = 60 * 60 * 1000L

/** Outcome of a check. */
sealed interface UpdateCheck {
    data object UpToDate : UpdateCheck
    /** `url`: page of the release; `apkUrl`, `checksumsUrl`: its files, `null` when not published. */
    data class Available(
        val version: String,
        val url: String,
        val apkUrl: String? = null,
        val checksumsUrl: String? = null,
    ) : UpdateCheck {
        /** Can be installed from the app. */
        val installable get() = apkUrl != null && checksumsUrl != null
    }

    /** Nothing published (GitHub answers 404). */
    data object NoRelease : UpdateCheck
    data object Offline : UpdateCheck

    /** GitHub answered something else (rate limit, unreadable answer). */
    data object Failed : UpdateCheck

    /** Sentence shown to the user; `current`: the installed version. */
    fun message(current: String): String = when (this) {
        UpToDate -> tr("À jour ($current)", "Up to date ($current)")
        is Available -> if (installable) tr("Version $version disponible.", "Version $version available.")
        else tr("Version $version disponible — voir sur GitHub : $url", "Version $version available — see on GitHub: $url")
        NoRelease -> tr("Aucune version publiée pour le moment.", "No version published yet.")
        Offline -> tr("Impossible de joindre GitHub : vérifie la connexion.", "Could not reach GitHub: check the connection.")
        Failed -> tr("GitHub n'a pas pu répondre, réessaie plus tard.", "GitHub could not answer, try again later.")
    }
}

private val VERSION = Regex("""v?(\d+)\.(\d+)\.(\d+)(\+.*)?""")

/** `v1.2.3` or `1.2.3`; `null` otherwise (a suffix such as `-rc1` included). */
private fun parseVersion(text: String): List<Long>? {
    val match = VERSION.matchEntire(text.trim()) ?: return null
    return (1..3).map { match.groupValues[it].toLongOrNull() ?: return null }
}

/** Is `latest` a later version than `current`? `false` if either cannot be read. */
fun isNewer(current: String, latest: String): Boolean {
    val c = parseVersion(current) ?: return false
    val l = parseVersion(latest) ?: return false
    val different = c.indices.firstOrNull { c[it] != l[it] } ?: return false
    return l[different] > c[different]
}

/** Reads GitHub's description of the latest release. */
fun evaluateRelease(current: String, json: String): UpdateCheck {
    val release = runCatching { Json.parseToJsonElement(json) as JsonObject }.getOrNull() ?: return UpdateCheck.Failed
    fun text(key: String) = (release[key] as? JsonPrimitive)?.takeIf { it.isString }?.content
    fun flag(key: String) = (release[key] as? JsonPrimitive)?.booleanOrNull == true

    val tag = text("tag_name")?.trim()
    val url = text("html_url")
    if (tag == null || url == null) return UpdateCheck.Failed
    if (flag("draft") || flag("prerelease")) return UpdateCheck.NoRelease
    if (parseVersion(tag) == null || !url.startsWith("https://")) return UpdateCheck.Failed
    if (!isNewer(current, tag)) return UpdateCheck.UpToDate

    fun asset(name: String): String? = (release["assets"] as? JsonArray).orEmpty()
        .filterIsInstance<JsonObject>()
        .firstOrNull { (it["name"] as? JsonPrimitive)?.content == name }
        ?.let { it["browser_download_url"] as? JsonPrimitive }
        ?.content?.takeIf { it.startsWith("https://") }
    return UpdateCheck.Available(tag.removePrefix("v"), url, asset(APK_NAME), asset(CHECKSUMS_NAME))
}

/** Asks GitHub for the latest release. */
suspend fun checkUpdate(current: String, address: String = LATEST): UpdateCheck = withContext(Dispatchers.IO) {
    val request = Request.Builder()
        .url(address)
        .header("User-Agent", "Lantern/$current")
        .header("Accept", "application/vnd.github+json")
        .build()
    try {
        http.newBuilder().callTimeout(8, TimeUnit.SECONDS).build().newCall(request).execute().use { resp ->
            when {
                resp.isSuccessful -> evaluateRelease(current, resp.body.bounded(MAX_RELEASE).readUtf8())
                resp.code == 404 -> UpdateCheck.NoRelease
                else -> UpdateCheck.Failed
            }
        }
    } catch (e: BodyTooLargeException) {
        UpdateCheck.Failed
    } catch (e: IOException) {
        UpdateCheck.Offline
    }
}

/** Why an update could not be installed. */
enum class UpdateFailure {
    /** Address refused: not HTTPS. */
    Insecure,

    /** Download cut, refused by the server, or no room left on the device. */
    Download,
    TooLarge,

    /** `SHA256SUMS.txt` says nothing about the APK. */
    NoChecksum,

    /** The APK is not the one published. */
    Mismatch,

    /** Android has nothing to install it with, or refused. */
    Installer;

    fun message(): String = when (this) {
        Insecure -> tr("Adresse de téléchargement non sécurisée : mise à jour refusée.", "Insecure download address: update refused.")
        Download -> tr("Téléchargement impossible : vérifie la connexion et l'espace libre, puis réessaie.", "Could not download: check the connection and the free space, then try again.")
        TooLarge -> tr("Fichier trop volumineux : mise à jour refusée.", "File too large: update refused.")
        NoChecksum -> tr("Empreinte SHA-256 introuvable : mise à jour refusée.", "SHA-256 checksum not found: update refused.")
        Mismatch -> tr("Le fichier reçu ne correspond pas à celui publié : il a été supprimé. Réessaie.", "The file received is not the one published: it was deleted. Try again.")
        Installer -> tr("Android n'a pas pu ouvrir l'installateur.", "Android could not open the installer.")
    }
}

class UpdateException(val reason: UpdateFailure, cause: Throwable? = null) : IOException(reason.name, cause)

/** Where the installation of an update stands. */
sealed interface InstallState {
    data object Idle : InstallState

    /** `fraction`: 0 to 1, `null` while the size is unknown. */
    data class Downloading(val fraction: Float?) : InstallState
    data object Verifying : InstallState

    /** Downloaded and verified: the system's installer was opened, or waits for the user. */
    data object Ready : InstallState

    /** Android does not let the app install others yet: its settings were opened. */
    data object PermissionNeeded : InstallState
    data class Failed(val reason: UpdateFailure) : InstallState

    val busy get() = this is Downloading || this is Verifying

    /** Sentence shown to the user; `null`: nothing to tell. */
    fun message(): String? = when (this) {
        Idle -> null
        is Downloading -> tr("Téléchargement de la mise à jour…", "Downloading the update…")
        Verifying -> tr("Vérification du fichier…", "Verifying the file…")
        Ready -> tr(
            "Mise à jour prête : confirme dans l'installateur d'Android. S'il n'est pas ouvert, appuie de nouveau sur Installer.",
            "Update ready: confirm in Android's installer. If it is not open, press Install again.",
        )
        PermissionNeeded -> tr(
            "Autorise Lantern à installer des applications inconnues dans les paramètres d'Android, puis appuie de nouveau sur Installer.",
            "Allow Lantern to install unknown apps in Android's settings, then press Install again.",
        )
        is Failed -> reason.message()
    }
}

private val CHECKSUM_LINE = Regex("""([0-9a-fA-F]{64}) [ *](.+)""")

/** SHA-256 of `name` in the output of `sha256sum`; `null` if absent, or given twice differently. */
fun findChecksum(sums: String, name: String = APK_NAME): String? = sums.lineSequence()
    .mapNotNull { CHECKSUM_LINE.matchEntire(it.trim()) }
    .filter { it.groupValues[2] == name }
    .map { it.groupValues[1].lowercase() }
    .distinct().singleOrNull()

fun sha256(file: File): String {
    val digest = MessageDigest.getInstance("SHA-256")
    file.inputStream().use { input ->
        val buffer = ByteArray(64 * 1024)
        while (true) {
            val n = input.read(buffer)
            if (n < 0) break
            digest.update(buffer, 0, n)
        }
    }
    return digest.digest().joinToString("") { "%02x".format(it) }
}

/** (GitHub redirects to its storage: never from HTTPS to HTTP) */
private fun OkHttpClient.open(url: String): Response {
    if (!url.startsWith("https://")) throw UpdateException(UpdateFailure.Insecure)
    // (identity: the size announced is then that of the file)
    val request = Request.Builder().url(url)
        .header("User-Agent", "Lantern/${BuildConfig.VERSION_NAME}")
        .header("Accept-Encoding", "identity")
        .build()
    val response = newBuilder().followSslRedirects(false).build().newCall(request).execute()
    if (!response.isSuccessful) {
        response.close()
        throw UpdateException(UpdateFailure.Download)
    }
    return response
}

/**
 * Downloads the APK of `release` into `dir` and returns it once verified; throws
 * `UpdateException` otherwise, leaving nothing behind. One already there and still
 * matching (the installer was dismissed) is not downloaded again.
 */
suspend fun downloadUpdate(
    release: UpdateCheck.Available,
    dir: File,
    client: OkHttpClient = http,
    maxBytes: Long = MAX_APK,
    onState: (InstallState) -> Unit = {},
): File = withContext(Dispatchers.IO) {
    val apkUrl = release.apkUrl ?: throw UpdateException(UpdateFailure.Download)
    val checksumsUrl = release.checksumsUrl ?: throw UpdateException(UpdateFailure.NoChecksum)
    if (!apkUrl.startsWith("https://")) throw UpdateException(UpdateFailure.Insecure)
    val apk = File(dir, APK_NAME)
    val partial = File(dir, "$APK_NAME.tmp")
    try {
        val sums = client.open(checksumsUrl).use { resp ->
            val source = resp.body.source()
            if (source.request(MAX_CHECKSUMS + 1)) throw UpdateException(UpdateFailure.TooLarge)
            source.readUtf8()
        }
        val expected = findChecksum(sums) ?: throw UpdateException(UpdateFailure.NoChecksum)
        if (apk.isFile && sha256(apk) == expected) return@withContext apk

        cleanUpdates(dir, olderThan = 0)
        if (!dir.isDirectory && !dir.mkdirs()) throw UpdateException(UpdateFailure.Download)
        client.open(apkUrl).use { resp ->
            val total = resp.body.contentLength()
            if (total > maxBytes) throw UpdateException(UpdateFailure.TooLarge)
            val input = resp.body.byteStream()
            partial.outputStream().use { output ->
                val buffer = ByteArray(64 * 1024)
                var done = 0L
                var shown = -1L
                while (true) {
                    ensureActive()
                    val n = input.read(buffer)
                    if (n < 0) break
                    done += n
                    if (done > maxBytes) throw UpdateException(UpdateFailure.TooLarge)
                    output.write(buffer, 0, n)
                    // (once per percent: the page is not redrawn at each block)
                    if (total > 0 && done * 100 / total != shown) {
                        shown = done * 100 / total
                        onState(InstallState.Downloading(done.toFloat() / total))
                    }
                }
            }
        }
        onState(InstallState.Verifying)
        if (sha256(partial) != expected) throw UpdateException(UpdateFailure.Mismatch)
        if (!partial.renameTo(apk)) throw UpdateException(UpdateFailure.Download)
        apk
    } catch (e: UpdateException) {
        throw e
    } catch (e: IOException) {
        throw UpdateException(UpdateFailure.Download, e)
    } catch (e: IllegalArgumentException) { // (address OkHttp cannot read)
        throw UpdateException(UpdateFailure.Download, e)
    } finally {
        partial.delete()
    }
}

/**
 * Deletes the downloads left in `dir`. At startup only the old ones: the system may start the
 * app again just to let its installer read the APK.
 */
fun cleanUpdates(dir: File, olderThan: Long = STALE_AFTER) {
    val now = System.currentTimeMillis()
    dir.listFiles()?.forEach { if (now - it.lastModified() >= olderThan || olderThan == 0L) it.delete() }
}

/** (the folder shared by `res/xml/file_paths.xml`) */
fun updatesDir(context: Context) = File(context.cacheDir, "updates")

/** May the app install others? Otherwise opens the Android settings page that allows it. */
private fun askToInstall(context: Context): Boolean {
    if (context.packageManager.canRequestPackageInstalls()) return true
    val settings = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}"))
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    try {
        context.startActivity(settings)
    } catch (e: ActivityNotFoundException) {
        // (the message on screen says what to allow)
    }
    return false
}

private fun openInstaller(context: Context, apk: File): InstallState = try {
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apk)
    context.startActivity(
        Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, "application/vnd.android.package-archive")
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
    )
    InstallState.Ready
} catch (e: ActivityNotFoundException) {
    InstallState.Failed(UpdateFailure.Installer)
} catch (e: SecurityException) {
    InstallState.Failed(UpdateFailure.Installer)
}

/** The update being installed: it goes on when the user leaves the settings page. (main thread) */
object UpdateInstaller {
    var state by mutableStateOf<InstallState>(InstallState.Idle)
        private set

    /** The release last asked for, offered again when the settings page is opened again. */
    var release: UpdateCheck.Available? = null
        private set

    fun start(context: Context, release: UpdateCheck.Available) {
        if (state.busy || !release.installable) return
        val app = context.applicationContext
        this.release = release
        // (asked before the download: Android may stop the app when the user allows it)
        if (!askToInstall(app)) {
            state = InstallState.PermissionNeeded
            return
        }
        state = InstallState.Downloading(null)
        App.scope.launch {
            state = try {
                val apk = downloadUpdate(release, updatesDir(app)) { state = it }
                // (nothing opens over a video or another page)
                if (App.stack.lastOrNull() is SettingsScreen) openInstaller(app, apk) else InstallState.Ready
            } catch (e: UpdateException) {
                InstallState.Failed(e.reason)
            }
        }
    }

    /** Forgets the outcome of the last attempt. */
    fun reset() {
        if (state.busy) return
        state = InstallState.Idle
        release = null
    }
}
