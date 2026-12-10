package com.daniel.todont

import android.app.Activity
import android.net.Uri
import android.os.Bundle
import android.widget.Button
import android.widget.EditText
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
        findViewById<Button>(R.id.save_defaults).setOnClickListener {
            val l = lead.text.toString().toIntOrNull()
            val n = nag.text.toString().toIntOrNull()
            if (l == null || n == null || l < 0 || n < 0) {
                Toast.makeText(this, "Enter whole minutes, 0 or more.", Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            Core.request("set_defaults", "lead" to l, "nag" to n)
            Toast.makeText(this, "Saved.", Toast.LENGTH_SHORT).show()
        }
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
