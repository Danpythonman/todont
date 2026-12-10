package com.daniel.todont

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.View
import android.os.PowerManager
import android.widget.Button
import android.widget.EditText
import android.widget.GridLayout
import android.widget.ImageView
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
        Core.open(this)
        findViewById<Button>(R.id.back).setOnClickListener { finish() }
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
                showPushStatus()
                return@setOnClickListener
            }
            serverStatus.text = "syncing…"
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
        // Instant sync only means something with a server.
        val on = Settings.configured(this)
        for (v in listOf(R.id.push_status, R.id.push_help, R.id.push)) {
            findViewById<View>(v).visibility = if (on || pkg != null) View.VISIBLE else View.GONE
        }
        findViewById<TextView>(R.id.push_status).text = when {
            pkg == null -> "[ ] instant sync"
            Push.endpoint(this) == null -> "[ ] instant sync: waiting for $pkg…"
            else -> "[x] instant sync, via $pkg"
        }
        findViewById<TextView>(R.id.push_help).text = if (pkg == null) {
            "Without it, changes from other devices arrive every 30 minutes or when you open the app. With the ntfy app, in seconds."
        } else ""
        findViewById<Button>(R.id.push).text = if (pkg == null) "set up" else "turn off"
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
        val battery = View.OnClickListener {
            startActivity(
                Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                    .setData(Uri.fromParts("package", packageName, null))
            )
        }
        findViewById<Button>(R.id.battery).setOnClickListener(battery)
        findViewById<Button>(R.id.battery_settings).setOnClickListener(battery)
        findViewById<Button>(R.id.test).setOnClickListener { Notify.test(this) }
        buildPickers()
        showLook()
    }

    /** Swatches for the 10 colors and tiles for the 16 icons. */
    private fun buildPickers() {
        val dp = resources.displayMetrics.density
        val colors = findViewById<GridLayout>(R.id.colors)
        for (c in NotifColor.entries) {
            val v = View(this)
            v.contentDescription = c.label
            v.setOnClickListener { pick(Look.icon(this), c) }
            colors.addView(v, cell((44 * dp).toInt(), (6 * dp).toInt()))
        }
        val icons = findViewById<GridLayout>(R.id.icons)
        for (i in NotifIcon.entries) {
            val v = ImageView(this)
            v.setImageResource(i.res)
            v.contentDescription = i.label
            v.scaleType = ImageView.ScaleType.CENTER
            v.setOnClickListener { pick(i, Look.color(this)) }
            icons.addView(v, cell((44 * dp).toInt(), (4 * dp).toInt()))
        }
    }

    /** A grid cell that shares the row's width equally. */
    private fun cell(height: Int, gap: Int) = GridLayout.LayoutParams(
        GridLayout.spec(GridLayout.UNDEFINED),
        GridLayout.spec(GridLayout.UNDEFINED, 1f),
    ).apply {
        width = 0
        this.height = height
        setMargins(0, 0, gap, gap)
    }

    private fun pick(icon: NotifIcon, color: NotifColor) {
        if (icon == Look.icon(this) && color == Look.color(this)) return
        Look.set(this, icon, color)
        // Re-post what's showing in the new look.
        Notify.repaint(this)
        showLook()
    }

    /** Marks the chosen swatch and icon (reversed, like a chosen option) and the preview. */
    private fun showLook() {
        val icon = Look.icon(this)
        val color = Look.color(this)
        val dp = resources.displayMetrics.density
        val fg = getColor(R.color.fg)
        val bg = getColor(R.color.bg)
        findViewById<TextView>(R.id.color_label).text = "color: ${color.label.lowercase()}"
        findViewById<TextView>(R.id.icon_label).text = "icon: ${icon.label.lowercase()}"
        findViewById<ImageView>(R.id.badge).setImageBitmap(Look.badge(this, (40 * dp).toInt()))
        val colors = findViewById<GridLayout>(R.id.colors)
        NotifColor.entries.forEachIndexed { k, c ->
            colors.getChildAt(k).background = android.graphics.drawable.GradientDrawable().apply {
                setColor(c.argb)
                setStroke((2 * dp).toInt(), if (c == color) fg else bg)
            }
        }
        val icons = findViewById<GridLayout>(R.id.icons)
        NotifIcon.entries.forEachIndexed { k, i ->
            val v = icons.getChildAt(k) as ImageView
            val on = i == icon
            v.setBackgroundResource(R.drawable.chip)
            v.isSelected = on
            v.imageTintList = android.content.res.ColorStateList.valueOf(if (on) bg else getColor(R.color.dim))
        }
    }

    override fun onRequestPermissionsResult(code: Int, perms: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(code, perms, results)
        showNotificationStatus()
        Notify.refresh(this)
    }

    /** "[x] …" when fine; "[ ] … (tap to fix)" in the overdue color when not. */
    private fun showNotificationStatus() {
        val power = getSystemService(PowerManager::class.java)
        check(R.id.allow_notifications, Notify.canPost(this), "notifications on")
        check(R.id.allow_dnd, Notify.hasDndAccess(this), "break through do not disturb")
        // Samsung's "Unrestricted" battery setting is this exemption.
        check(R.id.battery, power.isIgnoringBatteryOptimizations(packageName), "battery unrestricted")
    }

    private fun check(id: Int, ok: Boolean, what: String) {
        findViewById<Button>(id).apply {
            text = if (ok) "[x] $what" else "[ ] $what (tap to fix)"
            setTextColor(getColor(if (ok) R.color.fg else R.color.late))
            isEnabled = !ok
        }
    }

    /** todont://setup?url=…&token=…, printed by `td config show`. */
    private fun fromLink(link: Uri) {
        if (link.scheme != "todont" || link.host != "setup") return
        val u = link.getQueryParameter("url") ?: return
        val t = link.getQueryParameter("token") ?: return
        url.setText(u)
        token.setText(t)
        serverStatus.text = "Filled in from the setup link. Tap save and sync."
    }

    private fun showDefaults() {
        val d = Core.obj("defaults")
        lead.setText(d.getInt("lead").toString())
        nag.setText(d.getInt("nag").toString())
    }
}
