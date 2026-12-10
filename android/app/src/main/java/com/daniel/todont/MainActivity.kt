package com.daniel.todont

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.os.Build
import android.content.Intent
import android.os.Bundle
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.Button
import android.widget.CheckBox
import android.widget.ListView
import android.widget.TextView
import android.widget.Toast

/** The task list: what `td ls` shows, with done/undo, add and edit. */
class MainActivity : Activity() {
    private lateinit var adapter: TaskAdapter
    private lateinit var status: TextView
    private lateinit var showDone: CheckBox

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
        status = findViewById(R.id.status)
        showDone = findViewById(R.id.show_done)
        adapter = TaskAdapter()
        val list = findViewById<ListView>(R.id.list)
        list.adapter = adapter
        list.emptyView = findViewById(R.id.empty)
        list.setOnItemClickListener { _, _, pos, _ -> edit(adapter.getItem(pos).id) }
        showDone.setOnCheckedChangeListener { _, _ -> refresh() }
        findViewById<Button>(R.id.add).setOnClickListener { edit(null) }
        findViewById<Button>(R.id.sync).setOnClickListener { sync(announce = true) }
        findViewById<Button>(R.id.settings).setOnClickListener {
            startActivity(Intent(this, SettingsActivity::class.java))
        }
    }

    override fun onResume() {
        super.onResume()
        Core.refreshTimeZone()
        Notify.refresh(this)
        refresh()
        sync(announce = false)
    }

    private fun edit(id: Long?) {
        val i = Intent(this, EditActivity::class.java)
        if (id != null) i.putExtra(EditActivity.EXTRA_ID, id)
        startActivity(i)
    }

    fun refresh() {
        adapter.tasks = Core.tasks(showDone.isChecked)
        adapter.notifyDataSetChanged()
    }

    private fun sync(announce: Boolean) {
        if (!Settings.configured(this)) {
            status.text = if (announce) "Sync isn't set up; see Settings." else ""
            return
        }
        status.text = "Syncing…"
        Sync.inBackground(this) { r ->
            status.text = r.message
            if (announce && !r.ok) Toast.makeText(this, r.message, Toast.LENGTH_LONG).show()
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
            v.findViewById<TextView>(R.id.title).text = t.title
            val detail = listOfNotNull(
                t.dueText,
                t.remindLabel.takeIf { it != "default" }?.let { "remind $it" },
                t.nagLabel.takeIf { it != "default" }?.let { "nag $it" },
            ).joinToString(" · ")
            v.findViewById<TextView>(R.id.detail).apply {
                text = detail
                visibility = if (detail.isEmpty()) View.GONE else View.VISIBLE
            }
            v.findViewById<TextView>(R.id.synced).text =
                if (!Settings.configured(this@MainActivity)) "" else if (t.synced) "✓" else "○"
            v.findViewById<CheckBox>(R.id.done).apply {
                setOnCheckedChangeListener(null)
                isChecked = t.done
                setOnCheckedChangeListener { _, checked ->
                    Core.request("done", "id" to t.id, "done" to checked)
                    Notify.refresh(this@MainActivity)
                    refresh()
                    sync(announce = false)
                }
            }
            return v
        }
    }
}
