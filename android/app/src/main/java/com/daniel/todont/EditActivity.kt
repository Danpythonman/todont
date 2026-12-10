package com.daniel.todont

import android.app.Activity
import android.app.AlertDialog
import android.os.Bundle
import android.text.Editable
import android.text.TextWatcher
import android.view.View
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.EditText
import android.widget.Spinner
import android.widget.TextView
import org.json.JSONArray

/** Add or edit a task: the TUI's form (Title, Due, Remind, Nag). */
class EditActivity : Activity() {
    companion object {
        const val EXTRA_ID = "id"
    }

    private var id: Long? = null
    private lateinit var title: EditText
    private lateinit var due: EditText
    private lateinit var preview: TextView
    private lateinit var remind: Spinner
    private lateinit var nag: Spinner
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

        val choices = Core.obj("choices")
        remindRaw = fill(remind, choices.getJSONArray("remind"))
        nagRaw = fill(nag, choices.getJSONArray("nag"))

        id = intent.getLongExtra(EXTRA_ID, -1).takeIf { it >= 0 }
        val delete = findViewById<Button>(R.id.delete)
        val existing = id?.let { Task(Core.obj("get", "id" to it)) }
        if (existing != null) {
            setTitle("Edit task")
            title.setText(existing.title)
            title.setSelection(title.length())
            due.setText(existing.dueEdit ?: "")
            select(remind, remindRaw, existing.remind)
            select(nag, nagRaw, existing.nag)
        } else {
            setTitle("Add task")
            delete.visibility = View.GONE
        }
        due.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun afterTextChanged(s: Editable?) = showDue()
        })
        showDue()

        findViewById<Button>(R.id.save).setOnClickListener { save() }
        findViewById<Button>(R.id.cancel).setOnClickListener { finish() }
        delete.setOnClickListener {
            AlertDialog.Builder(this)
                .setMessage("Delete \"${existing?.title}\"?")
                .setPositiveButton("Delete") { _, _ ->
                    Core.request("remove", "id" to id)
                    Notify.refresh(this)
                    Sync.inBackground(this)
                    finish()
                }
                .setNegativeButton("Cancel", null)
                .show()
        }
    }

    private fun fill(spinner: Spinner, items: JSONArray): List<Long?> {
        val labels = (0 until items.length()).map { items.getJSONObject(it).getString("label") }
        spinner.adapter = ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, labels)
        return (0 until items.length()).map {
            val o = items.getJSONObject(it)
            if (o.isNull("raw")) null else o.getLong("raw")
        }
    }

    /** Selects [raw], adding it to the list if it isn't a preset (set from td). */
    @Suppress("UNCHECKED_CAST")
    private fun select(spinner: Spinner, raws: List<Long?>, raw: Long?) {
        val i = raws.indexOf(raw)
        if (i >= 0) {
            spinner.setSelection(i)
            return
        }
        val adapter = spinner.adapter as ArrayAdapter<String>
        adapter.add("custom ($raw)")
        if (spinner === remind) remindRaw = remindRaw + raw else nagRaw = nagRaw + raw
        spinner.setSelection(adapter.count - 1)
    }

    /** Shows the date the core understood, as the TUI does while typing. */
    private fun showDue() {
        val text = due.text.toString()
        preview.text = when {
            text.isBlank() -> "No due date"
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
                "remind" to remindRaw[remind.selectedItemPosition],
                "nag" to nagRaw[nag.selectedItemPosition],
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
