package com.daniel.todont

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.util.TimeZone

/** A failed core call; [field] names the form field at fault, if any. */
class CoreException(message: String, val field: String?) : Exception(message)

/**
 * The Rust core (todont-core, through android/jni). Every call is one JSON
 * request and one JSON reply; see android/jni/src/bridge.rs for the ops.
 * Thread-safe: the core serializes calls itself.
 */
object Core {
    init {
        System.loadLibrary("todont")
    }

    @JvmStatic
    private external fun call(request: String): String

    @Volatile
    private var opened = false

    /** Opens the database once per process. Cheap to call again. */
    fun open(ctx: Context) {
        if (opened) return
        synchronized(this) {
            if (opened) return
            val path = ctx.applicationContext.getDatabasePath("todont.db")
            path.parentFile?.mkdirs()
            request("open", "path" to path.path, "tz" to TimeZone.getDefault().id)
            opened = true
        }
    }

    /** Re-reads the phone's time zone, e.g. after travelling. */
    fun refreshTimeZone() {
        request("tz", "tz" to TimeZone.getDefault().id)
    }

    /** Runs [op]; returns its result (a JSONObject, JSONArray, number or null). */
    fun request(op: String, vararg args: Pair<String, Any?>): Any? {
        val req = JSONObject().put("op", op)
        for ((k, v) in args) req.put(k, v ?: JSONObject.NULL)
        val reply = JSONObject(call(req.toString()))
        if (reply.has("err")) {
            throw CoreException(reply.getString("err"), reply.optString("field").ifEmpty { null })
        }
        return reply.opt("ok").takeUnless { it == JSONObject.NULL }
    }

    fun obj(op: String, vararg args: Pair<String, Any?>) = request(op, *args) as JSONObject
    fun arr(op: String, vararg args: Pair<String, Any?>) = request(op, *args) as JSONArray

    fun tasks(all: Boolean): List<Task> = arr("tasks", "all" to all).let { a ->
        (0 until a.length()).map { Task(a.getJSONObject(it)) }
    }
}

/** A task as the core describes it for display. */
class Task(j: JSONObject) {
    val id = j.getLong("id")
    val title: String = j.getString("title")
    val done = j.getBoolean("done")
    val due: Long? = if (j.isNull("due")) null else j.getLong("due")
    val dueText: String? = if (j.isNull("due_text")) null else j.getString("due_text")
    /** For the edit form: parses back to exactly [due]. */
    val dueEdit: String? = if (j.isNull("due_edit")) null else j.getString("due_edit")
    val remind: Long? = if (j.isNull("remind")) null else j.getLong("remind")
    val nag: Long? = if (j.isNull("nag")) null else j.getLong("nag")
    val remindLabel: String = j.getString("remind_label")
    val nagLabel: String = j.getString("nag_label")
    val synced = j.getBoolean("synced")
    /** How overdue an open task is, e.g. "5h 26m"; null if it isn't. */
    val late: String? = if (j.isNull("late")) null else j.getString("late")
}
