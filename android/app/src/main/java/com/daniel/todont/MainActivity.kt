package com.daniel.todont

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Paint
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.Button
import android.widget.ListView
import android.widget.TextView
import android.widget.Toast

/** The task list: what `td ls` shows, with done/undo, add and edit. */
class MainActivity : Activity() {
    private lateinit var adapter: TaskAdapter
    private lateinit var status: Button
    private lateinit var showDoneButton: Button
    private var showDone = false
    private var syncing = false
    private var lastSync: SyncResult? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        Core.open(this)
        if (Build.VERSION.SDK_INT >= 33 && savedInstanceState == null &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
        }
        SyncJob.schedule(this)
        showDone = savedInstanceState?.getBoolean("show_done") ?: false
        status = findViewById(R.id.status)
        adapter = TaskAdapter()
        val list = findViewById<ListView>(R.id.list)
        showDoneButton = layoutInflater.inflate(R.layout.row_show_done, list, false) as Button
        showDoneButton.setOnClickListener {
            showDone = !showDone
            refresh()
        }
        list.addFooterView(showDoneButton, null, false)
        list.adapter = adapter
        list.emptyView = findViewById(R.id.empty)
        list.setOnItemClickListener { _, _, pos, _ -> edit(adapter.getItem(pos).id) }
        findViewById<Button>(R.id.add).setOnClickListener { edit(null) }
        status.setOnClickListener {
            val failed = lastSync?.takeIf { !it.ok }
            if (failed != null) Toast.makeText(this, failed.message, Toast.LENGTH_LONG).show()
            sync()
        }
        findViewById<Button>(R.id.settings).setOnClickListener {
            startActivity(Intent(this, SettingsActivity::class.java))
        }
    }

    override fun onSaveInstanceState(out: Bundle) {
        super.onSaveInstanceState(out)
        out.putBoolean("show_done", showDone)
    }

    override fun onResume() {
        super.onResume()
        Core.refreshTimeZone()
        Notify.refresh(this)
        refresh()
        sync()
    }

    private fun edit(id: Long?) {
        val i = Intent(this, EditActivity::class.java)
        if (id != null) i.putExtra(EditActivity.EXTRA_ID, id)
        startActivity(i)
    }

    fun refresh() {
        val all = Core.tasks(true)
        val done = all.count { it.done }
        adapter.tasks = if (showDone) all else all.filter { !it.done }
        adapter.notifyDataSetChanged()
        showDoneButton.text = if (showDone) "hide done" else "show done ($done)"
        showDoneButton.visibility = if (done == 0 && !showDone) View.GONE else View.VISIBLE
        showStatus(all)
    }

    /** "● synced", "⠋ syncing", "○ 2 to send" or "! not synced"; nothing without a server. */
    private fun showStatus(all: List<Task>) {
        if (!Settings.configured(this)) {
            status.visibility = View.GONE
            return
        }
        status.visibility = View.VISIBLE
        val unsent = all.count { !it.synced }
        val failed = lastSync?.ok == false
        status.text = when {
            syncing -> "⠋ syncing"
            failed -> "! not synced"
            unsent > 0 -> "○ $unsent to send"
            else -> "● synced"
        }
        status.setTextColor(getColor(if (failed) R.color.late else R.color.dim))
    }

    private fun sync() {
        if (!Settings.configured(this) || syncing) return
        syncing = true
        refresh()
        Sync.inBackground(this) { r ->
            syncing = false
            lastSync = r
            refresh()
        }
    }

    private inner class TaskAdapter : BaseAdapter() {
        var tasks: List<Task> = emptyList()

        override fun getCount() = tasks.size
        override fun getItem(position: Int) = tasks[position]
        override fun getItemId(position: Int) = tasks[position].id

        override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
            val v = convertView ?: layoutInflater.inflate(R.layout.row_task, parent, false)
            val t = tasks[position]
            val late = t.late != null
            val dim = getColor(R.color.dim)
            val lateColor = getColor(R.color.late)
            v.findViewById<TextView>(R.id.id).text = t.id.toString()
            v.findViewById<TextView>(R.id.title).apply {
                text = t.title
                setTextColor(getColor(if (t.done) R.color.faint else R.color.fg))
                paintFlags = if (t.done) paintFlags or Paint.STRIKE_THRU_TEXT_FLAG
                else paintFlags and Paint.STRIKE_THRU_TEXT_FLAG.inv()
            }
            val detail = if (t.done) "done" else listOfNotNull(
                t.dueText,
                t.late?.let { "$it late" },
                t.remindLabel.takeIf { it != "default" }?.let { "remind " + Labels.short(it) },
                t.nagLabel.takeIf { it != "default" }?.let { "nag " + Labels.short(it) },
            ).joinToString(" · ")
            v.findViewById<TextView>(R.id.detail).apply {
                text = detail
                setTextColor(if (late) lateColor else dim)
                visibility = if (detail.isEmpty()) View.GONE else View.VISIBLE
            }
            v.findViewById<TextView>(R.id.box).apply {
                text = if (t.done) "[x]" else "[ ]"
                setTextColor(if (late) lateColor else dim)
                contentDescription = if (t.done) "Reopen ${t.title}" else "Done: ${t.title}"
                setOnClickListener {
                    Core.request("done", "id" to t.id, "done" to !t.done)
                    Notify.refresh(this@MainActivity)
                    refresh()
                    sync()
                }
            }
            return v
        }
    }
}

/** Remind/nag labels from the core, shortened where a word says the rest. */
object Labels {
    /** "15m before" → "15m", "every 1h" → "1h", "at due time" → "at due". */
    fun short(label: String) = when (label) {
        "at due time" -> "at due"
        else -> label.removeSuffix(" before").removePrefix("every ")
    }

    /** 90 → "1h 30m", 1440 → "1d", as the core words durations. */
    fun minutes(m: Long): String {
        val parts = listOfNotNull(
            (m / 1440).takeIf { it > 0 }?.let { "${it}d" },
            (m % 1440 / 60).takeIf { it > 0 }?.let { "${it}h" },
            (m % 60).takeIf { it > 0 }?.let { "${it}m" },
        )
        return parts.joinToString(" ").ifEmpty { "0m" }
    }
}
