package com.daniel.todont

import android.content.Context
import android.os.Handler
import android.os.Looper
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors

/** Where to sync; set in Settings or by a todont://setup link. */
object Settings {
    private fun prefs(ctx: Context) = ctx.getSharedPreferences("settings", Context.MODE_PRIVATE)

    fun url(ctx: Context): String = prefs(ctx).getString("url", "") ?: ""
    fun token(ctx: Context): String = prefs(ctx).getString("token", "") ?: ""
    fun configured(ctx: Context) = url(ctx).isNotBlank() && token(ctx).isNotBlank()

    fun setServer(ctx: Context, url: String, token: String) {
        prefs(ctx).edit().putString("url", url.trim()).putString("token", token.trim()).apply()
    }
}

/** What a sync did, worded for the user. */
data class SyncResult(val ok: Boolean, val message: String)

/**
 * The sync client: the core builds the request and applies the reply
 * (todont_core::sync); this does the HTTP, like td's ureq transport.
 */
object Sync {
    private const val TIMEOUT_MS = 10_000
    private val worker = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())

    /** Syncs on a background thread; [done] runs on the main thread. */
    fun inBackground(ctx: Context, done: (SyncResult) -> Unit = {}) {
        val app = ctx.applicationContext
        worker.execute {
            val r = now(app)
            main.post { done(r) }
        }
    }

    /** Syncs on this thread. Not on the main thread. */
    fun now(ctx: Context): SyncResult {
        if (!Settings.configured(ctx)) return SyncResult(false, "Sync isn't set up.")
        Core.open(ctx)
        val result = exchangeAll(ctx)
        // Pulled changes may add, move or finish reminders.
        Notify.refresh(ctx)
        return result
    }

    private fun exchangeAll(ctx: Context): SyncResult {
        return try {
            // A replaced server makes the core reset and ask again, once.
            repeat(3) {
                val reply = exchange(ctx)
                if (!reply.optBoolean("again")) {
                    val note = reply.optString("note").takeIf { reply.has("note") && !reply.isNull("note") }
                    val msg = "Synced: ${reply.getInt("pushed")} sent, ${reply.getInt("pulled")} received."
                    return SyncResult(true, if (note != null) "$msg $note" else msg)
                }
            }
            SyncResult(false, "The server kept changing; try again.")
        } catch (e: CoreException) {
            SyncResult(false, e.message ?: "Sync failed.")
        } catch (e: Exception) {
            SyncResult(false, "Can't reach the sync server: ${e.message ?: e.javaClass.simpleName}")
        }
    }

    private fun exchange(ctx: Context): JSONObject {
        val req = Core.obj("sync_start")
        val conn = URL(Settings.url(ctx).trimEnd('/') + "/sync").openConnection() as HttpURLConnection
        try {
            conn.requestMethod = "POST"
            conn.connectTimeout = TIMEOUT_MS
            conn.readTimeout = TIMEOUT_MS
            conn.doOutput = true
            conn.setRequestProperty("Authorization", "Bearer " + Settings.token(ctx))
            conn.setRequestProperty("Content-Type", "application/json")
            val headers = req.getJSONArray("headers")
            for (i in 0 until headers.length()) {
                val h = headers.getJSONArray(i)
                conn.setRequestProperty(h.getString(0), h.getString(1))
            }
            conn.outputStream.use { it.write(req.getString("body").toByteArray()) }
            val status = conn.responseCode
            val stream = if (status >= 400) conn.errorStream else conn.inputStream
            val body = stream?.use { it.readBytes().toString(Charsets.UTF_8) } ?: ""
            return Core.obj(
                "sync_finish",
                "status" to status,
                "protocol" to conn.getHeaderField("todont-protocol"),
                "version" to conn.getHeaderField("todont-version"),
                "body" to body,
            )
        } finally {
            conn.disconnect()
        }
    }
}
