package com.daniel.todont

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.View
import android.widget.AdapterView
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.EditText
import android.widget.Spinner
import android.widget.TextView
import android.widget.Toast

/** Sync server and reminder defaults. Also opens todont://setup links. */
class SettingsActivity : Activity() {
    private lateinit var url: EditText
    private lateinit var token: EditText
    private lateinit var serverStatus: TextView
    private lateinit var lead: EditText
    private lateinit var nag: EditText

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_settings)
        setTitle("Settings")
        Core.open(this)
        url = findViewById(R.id.url)
        token = findViewById(R.id.token)
        serverStatus = findViewById(R.id.server_status)
        lead = findViewById(R.id.lead)
        nag = findViewById(R.id.nag)

        url.setText(Settings.url(this))
        token.setText(Settings.token(this))
        intent?.data?.let { fromLink(it) }
        showDefaults()

        findViewById<Button>(R.id.save_server).setOnClickListener {
            Settings.setServer(this, url.text.toString(), token.text.toString())
            if (!Settings.configured(this)) {
                serverStatus.text = "Sync is off; tasks stay on this phone."
                return@setOnClickListener
            }
            serverStatus.text = "Syncing…"
            val warning = if (Settings.url(this).startsWith("http://")) {
                "\n\nThis address isn't encrypted (http://), so only use it on a network you trust."
            } else ""
            Sync.inBackground(this) { r ->
                serverStatus.text = r.message + warning
                showDefaults()
            }
        }
        setUpNotifications()
        findViewById<Button>(R.id.push).setOnClickListener {
            if (Push.distributor(this) != null) {
                Push.unlink(this)
                Sync.inBackground(this)
            } else if (!Push.link(this)) {
                Toast.makeText(this, "Install the ntfy app (or another UnifiedPush distributor) first.", Toast.LENGTH_LONG).show()
            }
            showPushStatus()
        }

        findViewById<Button>(R.id.save_defaults).setOnClickListener {
            val l = lead.text.toString().toIntOrNull()
            val n = nag.text.toString().toIntOrNull()
            if (l == null || n == null || l < 0 || n < 0) {
                Toast.makeText(this, "Enter whole minutes, 0 or more.", Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            Core.request("set_defaults", "lead" to l, "nag" to n)
            Notify.refresh(this)
            Toast.makeText(this, "Saved.", Toast.LENGTH_SHORT).show()
        }
    }

    override fun onResume() {
        super.onResume()
        showNotificationStatus()
        showPushStatus()
    }

    @Deprecated("Platform Activity API; fine without AndroidX")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == Push.LINK_REQUEST && !Push.onLinkResult(this, resultCode, data)) {
            Toast.makeText(this, "Instant sync wasn't set up.", Toast.LENGTH_SHORT).show()
        }
        showPushStatus()
    }

    // The endpoint arrives by broadcast, maybe after onResume.
    private val pushChanged = android.content.SharedPreferences.OnSharedPreferenceChangeListener { _, _ ->
        runOnUiThread { showPushStatus() }
    }

    override fun onStart() {
        super.onStart()
        Push.prefs(this).registerOnSharedPreferenceChangeListener(pushChanged)
    }

    override fun onStop() {
        Push.prefs(this).unregisterOnSharedPreferenceChangeListener(pushChanged)
        super.onStop()
    }

    private fun showPushStatus() {
        val pkg = Push.distributor(this)
        findViewById<TextView>(R.id.push_status).text = when {
            pkg == null -> "Off. Changes from other devices arrive at the next sync (every 30 minutes, or when you open the app). With the ntfy app installed, they can arrive in seconds."
            Push.endpoint(this) == null -> "Waiting for $pkg…"
            else -> "On, through $pkg."
        }
        findViewById<Button>(R.id.push).text = if (pkg == null) "Set up" else "Turn off"
    }

    private fun setUpNotifications() {
        findViewById<Button>(R.id.allow_notifications).setOnClickListener {
            if (Build.VERSION.SDK_INT >= 33 &&
                checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
            ) {
                requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
            } else {
                startActivity(
                    Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                        .putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, packageName)
                )
            }
        }
        findViewById<Button>(R.id.allow_dnd).setOnClickListener {
            startActivity(Intent(android.provider.Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS))
        }
        findViewById<Button>(R.id.battery).setOnClickListener {
            startActivity(
                Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                    .setData(Uri.fromParts("package", packageName, null))
            )
        }
        val icon = findViewById<Spinner>(R.id.icon)
        val color = findViewById<Spinner>(R.id.color)
        icon.adapter = ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, NotifIcon.entries.map { it.label })
        color.adapter = ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, NotifColor.entries.map { it.label })
        icon.setSelection(Look.icon(this).ordinal)
        color.setSelection(Look.color(this).ordinal)
        val save = object : AdapterView.OnItemSelectedListener {
            override fun onItemSelected(p: AdapterView<*>?, v: View?, pos: Int, id: Long) {
                val changed = icon.selectedItemPosition != Look.icon(this@SettingsActivity).ordinal ||
                    color.selectedItemPosition != Look.color(this@SettingsActivity).ordinal
                if (!changed) return
                Look.set(this@SettingsActivity, NotifIcon.entries[icon.selectedItemPosition], NotifColor.entries[color.selectedItemPosition])
                // Re-post what's showing in the new look.
                Notify.repaint(this@SettingsActivity)
            }

            override fun onNothingSelected(p: AdapterView<*>?) {}
        }
        icon.onItemSelectedListener = save
        color.onItemSelectedListener = save
        findViewById<Button>(R.id.test).setOnClickListener { Notify.test(this) }
    }

    override fun onRequestPermissionsResult(code: Int, perms: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(code, perms, results)
        showNotificationStatus()
        Notify.refresh(this)
    }

    private fun showNotificationStatus() {
        val lines = listOf(
            if (Notify.canPost(this)) "✓ Notifications are on." else "✗ Notifications are off.",
            if (Notify.hasDndAccess(this)) "✓ Reminders break through Do Not Disturb."
            else "✗ Reminders are silenced by Do Not Disturb.",
        )
        findViewById<TextView>(R.id.notif_status).text = lines.joinToString("\n")
    }

    /** todont://setup?url=…&token=…, printed by `td config show`. */
    private fun fromLink(link: Uri) {
        if (link.scheme != "todont" || link.host != "setup") return
        val u = link.getQueryParameter("url") ?: return
        val t = link.getQueryParameter("token") ?: return
        url.setText(u)
        token.setText(t)
        serverStatus.text = "Filled in from the setup link. Tap Save and sync."
    }

    private fun showDefaults() {
        val d = Core.obj("defaults")
        lead.setText(d.getInt("lead").toString())
        nag.setText(d.getInt("nag").toString())
    }
}
