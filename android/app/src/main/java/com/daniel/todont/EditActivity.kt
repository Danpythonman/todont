package com.daniel.todont

import android.app.Activity
import android.os.Bundle
import android.text.Editable
import android.text.TextWatcher
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import org.json.JSONArray

/** Add or edit a task: the TUI's form (title, due, remind, nag). */
class EditActivity : Activity() {
    companion object {
        const val EXTRA_ID = "id"
    }

    private var id: Long? = null
    private lateinit var title: EditText
    private lateinit var due: EditText
    private lateinit var preview: TextView
    private lateinit var remind: Choices
    private lateinit var nag: Choices
    private lateinit var remindRaw: List<Long?>
    private lateinit var nagRaw: List<Long?>

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_edit)
        Core.open(this)
        title = findViewById(R.id.title)
        due = findViewById(R.id.due)
        preview = findViewById(R.id.due_preview)
        remind = findViewById(R.id.remind)
        nag = findViewById(R.id.nag)

        id = intent.getLongExtra(EXTRA_ID, -1).takeIf { it >= 0 }
        val existing = id?.let { Task(Core.obj("get", "id" to it)) }
        val choices = Core.obj("choices")
        remindRaw = fill(remind, choices.getJSONArray("remind"), existing?.remind)
        nagRaw = fill(nag, choices.getJSONArray("nag"), existing?.nag)
        if (savedInstanceState != null) {
            remind.selected = savedInstanceState.getInt("remind")
            nag.selected = savedInstanceState.getInt("nag")
        }

        val heading = findViewById<TextView>(R.id.heading)
        val delete = findViewById<Button>(R.id.delete)
        if (existing != null) {
            heading.text = "edit ${existing.id}"
            if (savedInstanceState == null) {
                title.setText(existing.title)
                title.setSelection(title.length())
                due.setText(existing.dueEdit ?: "")
            }
        } else {
            heading.text = "add"
            delete.visibility = View.GONE
        }
        showDefaults()
        due.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun afterTextChanged(s: Editable?) = showDue()
        })
        showDue()

        findViewById<Button>(R.id.save).setOnClickListener { save() }
        findViewById<Button>(R.id.cancel).setOnClickListener { finish() }
        val confirm = findViewById<View>(R.id.confirm)
        delete.setOnClickListener {
            delete.visibility = View.GONE
            confirm.visibility = View.VISIBLE
        }
        findViewById<Button>(R.id.delete_no).setOnClickListener {
            confirm.visibility = View.GONE
            delete.visibility = View.VISIBLE
        }
        findViewById<Button>(R.id.delete_yes).setOnClickListener {
            Core.request("remove", "id" to id)
            Notify.refresh(this)
            Sync.inBackground(this)
            finish()
        }
    }

    override fun onSaveInstanceState(out: Bundle) {
        super.onSaveInstanceState(out)
        out.putInt("remind", remind.selected)
        out.putInt("nag", nag.selected)
    }

    /**
     * Fills a picker with the core's presets and selects [current]; a value
     * that isn't a preset (set from td) gets its own choice at the end.
     */
    private fun fill(picker: Choices, items: JSONArray, current: Long?): List<Long?> {
        val labels = mutableListOf<String>()
        val raws = mutableListOf<Long?>()
        for (i in 0 until items.length()) {
            val o = items.getJSONObject(i)
            labels += Labels.short(o.getString("label"))
            raws += if (o.isNull("raw")) null else o.getLong("raw")
        }
        if (current !in raws) {
            labels += "custom ($current)"
            raws += current
        }
        picker.setLabels(labels)
        picker.selected = raws.indexOf(current)
        return raws
    }

    /** What "default" means right now (the server's, or this phone's). */
    private fun showDefaults() {
        val d = Core.obj("defaults")
        val lead = d.getLong("lead")
        val every = d.getLong("nag")
        val r = if (lead == 0L) "at due" else "${Labels.minutes(lead)} before"
        val n = if (every == 0L) "off" else "every ${Labels.minutes(every)}"
        findViewById<TextView>(R.id.defaults).text = "default: remind $r, nag $n"
    }

    /** Shows the date the core understood, as the TUI does while typing. */
    private fun showDue() {
        val text = due.text.toString()
        preview.text = when {
            text.isBlank() -> "no due date"
            else -> try {
                "→ " + Core.obj("parse_due", "text" to text).getString("text")
            } catch (e: CoreException) {
                e.message
            }
        }
    }

    private fun save() {
        try {
            Core.request(
                "save",
                "id" to id,
                "title" to title.text.toString(),
                "due" to due.text.toString(),
                "remind" to remindRaw[remind.selected],
                "nag" to nagRaw[nag.selected],
            )
        } catch (e: CoreException) {
            // Like the TUI: stay open and point at the field at fault.
            val field = if (e.field == "due") due else title
            field.error = e.message
            field.requestFocus()
            return
        }
        Notify.refresh(this)
        Sync.inBackground(this)
        finish()
    }
}
