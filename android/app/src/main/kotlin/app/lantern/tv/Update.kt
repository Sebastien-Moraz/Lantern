// Looks for a newer release of Lantern on GitHub, as src/update.rs on the desktop.
// Nothing is downloaded or installed: the user is sent to the page of the release.
package app.lantern.tv

import app.lantern.tv.jellyfin.http
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import okhttp3.Request

private const val LATEST = "https://api.github.com/repos/Sebastien-Moraz/Lantern/releases/latest"

/** Outcome of a check. */
sealed interface UpdateCheck {
    data object UpToDate : UpdateCheck
    data class Available(val version: String, val url: String) : UpdateCheck

    /** Nothing published (GitHub answers 404). */
    data object NoRelease : UpdateCheck
    data object Offline : UpdateCheck

    /** GitHub answered something else (rate limit, unreadable answer). */
    data object Failed : UpdateCheck

    /** Sentence shown to the user; `current`: the installed version. */
    fun message(current: String): String = when (this) {
        UpToDate -> tr("À jour ($current)", "Up to date ($current)")
        is Available -> tr("Version $version disponible — voir sur GitHub : $url", "Version $version available — see on GitHub: $url")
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
    return if (isNewer(current, tag)) UpdateCheck.Available(tag.removePrefix("v"), url) else UpdateCheck.UpToDate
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
                resp.isSuccessful -> evaluateRelease(current, resp.body.string())
                resp.code == 404 -> UpdateCheck.NoRelease
                else -> UpdateCheck.Failed
            }
        }
    } catch (e: IOException) {
        UpdateCheck.Offline
    }
}
