package io.hookecho.HookEcho

import android.app.AlertDialog
import android.content.Context
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.text.Editable
import android.text.InputFilter
import android.text.InputType
import android.text.TextWatcher
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView

/** The studio's colours, light and dark. */
internal class StudioInk(context: Context) {
    val dark = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    private fun pick(night: Long, day: Long) = (if (dark) night else day).toInt()
    val base = pick(0xff0b0e13, 0xffeff2f6)
    val card = pick(0xff121821, 0xffffffff)
    val raised = pick(0xff1f2937, 0xffe3e9f1)
    val text = pick(0xfff1efe8, 0xff141a22)
    val quiet = pick(0xffa7b2c3, 0xff4d5a6b)
    val accent = pick(0xff7dd3f0, 0xff0b5f7e)
    val onAccent = pick(0xff0b0e13, 0xffffffff)
    val good = pick(0xff62d99a, 0xff146c43)
    val caution = pick(0xffff9645, 0xff9a4600)
}

/** One line of a list to choose from. [no] says why it cannot be chosen. */
internal data class Pick(val label: String, val note: String = "", val no: String = "", val chosen: Boolean = false)

/** The studio's few controls. Every one is at least 48 dp high and says its state in words. */
internal class StudioKit(val context: Context) {
    val ink = StudioInk(context)
    fun dp(n: Int) = (n * context.resources.displayMetrics.density).toInt()

    fun column(pad: Int = 0) = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        setPadding(dp(pad), dp(pad), dp(pad), dp(pad))
    }

    private fun shape(color: Int, radius: Int, edge: Int? = null) = GradientDrawable().apply {
        setColor(color)
        cornerRadius = dp(radius).toFloat()
        edge?.let { setStroke(dp(2), it) }
    }

    private fun press(shape: GradientDrawable) =
        RippleDrawable(ColorStateList.valueOf(ink.text and 0xffffff or 0x33000000), shape, null)

    fun LinearLayout.line(text: CharSequence, size: Float = 15f, color: Int = ink.quiet, bold: Boolean = false, top: Int = 4) =
        TextView(context).also {
            it.text = text
            it.textSize = size
            it.setTextColor(color)
            if (bold) it.typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            it.setLineSpacing(0f, 1.1f)
            addView(it, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(top) })
        }

    fun LinearLayout.card(title: String? = null, edge: Int? = null, draw: LinearLayout.() -> Unit): LinearLayout {
        val card = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            background = shape(ink.card, 18, edge)
            setPadding(dp(16), dp(14), dp(16), dp(16))
        }
        if (title != null) card.line(title, 17f, ink.text, bold = true, top = 0).also { heading(it) }
        card.draw()
        addView(card, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(12) })
        return card
    }

    fun heading(v: View) { if (android.os.Build.VERSION.SDK_INT >= 28) v.isAccessibilityHeading = true }

    private fun role(v: View, name: String, chosen: Boolean? = null) {
        v.accessibilityDelegate = object : View.AccessibilityDelegate() {
            override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
                super.onInitializeAccessibilityNodeInfo(host, info)
                info.className = name
                if (chosen != null) { info.isCheckable = true; info.isChecked = chosen }
            }
        }
    }

    /** [no] says why it cannot be used now; it is then shown under it rather than left to guess. */
    fun LinearLayout.action(name: String, main: Boolean = false, no: String = "", tag: String = name, run: () -> Unit) {
        val button = TextView(context).apply {
            text = name
            this.tag = tag
            textSize = 15f
            gravity = Gravity.CENTER
            minHeight = dp(48)
            setPadding(dp(12), dp(8), dp(12), dp(8))
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            val on = no.isEmpty()
            setTextColor(if (!on) ink.quiet else if (main) ink.onAccent else ink.text)
            background = press(shape(if (main && on) ink.accent else ink.raised, 14))
            isFocusable = true
            isEnabled = on
            role(this, Button::class.java.name)
            if (on) setOnClickListener { run() }
        }
        addView(button, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(10) })
        if (no.isNotEmpty()) line(no, 13f, top = 4)
    }

    /** A setting: its name, what it is now, and a list behind it. */
    fun LinearLayout.setting(name: String, value: String, no: String = "", run: () -> Unit) {
        val on = no.isEmpty()
        val row = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(52)
            setPadding(dp(14), dp(8), dp(12), dp(8))
            background = press(shape(ink.raised, 14))
            tag = name
            isFocusable = true
            isEnabled = on
            contentDescription = "$name, ${no.ifEmpty { value }}"
            role(this, Button::class.java.name)
            if (on) setOnClickListener { run() }
            addView(column().apply {
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                line(name, 13f, top = 0)
                line(if (on) value else no, if (on) 16f else 14f, if (on) ink.text else ink.quiet, top = 1)
            }, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
            if (on) addView(TextView(context).apply {
                text = "▾"
                textSize = 16f
                setTextColor(ink.quiet)
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
        }
        addView(row, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(8) })
    }

    /** A few choices side by side. */
    fun LinearLayout.chips(name: String, items: List<Pick>, run: (Int) -> Unit) {
        line(name, 13f, top = 10)
        val strip = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL }
        items.forEachIndexed { i, item ->
            strip.addView(TextView(context).apply {
                text = item.label
                tag = "$name/$i"
                textSize = 15f
                gravity = Gravity.CENTER
                minHeight = dp(48)
                setPadding(dp(6), dp(6), dp(6), dp(6))
                setTextColor(if (item.chosen) ink.onAccent else ink.text)
                background = press(shape(if (item.chosen) ink.accent else ink.raised, 14))
                contentDescription = "$name, ${item.label}"
                isFocusable = true
                role(this, "android.widget.RadioButton", item.chosen)
                setOnClickListener { if (!item.chosen) run(i) }
            }, LinearLayout.LayoutParams(0, MATCH_PARENT, 1f).apply { if (i > 0) leftMargin = dp(8) })
        }
        addView(strip, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(6) })
    }

    /** [changed] returns what is wrong with the text, or "". */
    fun LinearLayout.field(name: String, id: Int, value: String, max: Int, number: Boolean, unit: String = "", changed: (String) -> String): EditText {
        val label = line(if (unit.isEmpty()) name else "$name ($unit)", 13f, top = 10)
        val edit = EditText(context).apply {
            this.id = id
            tag = name
            setText(value)
            textSize = 16f
            setTextColor(ink.text)
            minHeight = dp(48)
            isSingleLine = true
            background = shape(ink.raised, 14)
            setPadding(dp(14), dp(8), dp(14), dp(8))
            filters = arrayOf(InputFilter.LengthFilter(max))
            inputType = if (number) InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_SIGNED or InputType.TYPE_NUMBER_FLAG_DECIMAL
                else InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            // Landscape would otherwise cover the whole screen, preview and all.
            imeOptions = android.view.inputmethod.EditorInfo.IME_FLAG_NO_EXTRACT_UI or android.view.inputmethod.EditorInfo.IME_ACTION_DONE
        }
        label.labelFor = id
        addView(edit, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(6) })
        val wrong = line("", 13f, ink.caution, top = 4).apply { visibility = View.GONE }
        edit.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun afterTextChanged(s: Editable) {
                val problem = changed(s.toString().trim())
                if (problem.isNotEmpty() && wrong.text != problem) wrong.announceForAccessibility(problem)
                wrong.text = problem
                wrong.visibility = if (problem.isEmpty()) View.GONE else View.VISIBLE
            }
        })
        return edit
    }

    /** A list to choose one from. What cannot be chosen stays in it with the reason. */
    fun choose(title: String, items: List<Pick>, run: (Int) -> Unit) {
        val adapter = object : ArrayAdapter<Pick>(context, 0, items) {
            override fun areAllItemsEnabled() = false
            override fun isEnabled(i: Int) = items[i].no.isEmpty()
            override fun getView(i: Int, old: View?, parent: ViewGroup) = pickRow(items[i])
        }
        AlertDialog.Builder(context).setTitle(title).setAdapter(adapter) { _, i -> run(i) }
            .setNegativeButton("Cancel", null).show()
    }

    fun pickRow(item: Pick): View = column().apply {
        minimumHeight = dp(52)
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(24), dp(8), dp(24), dp(8))
        line((if (item.chosen) "✓  " else "") + item.label, 16f, if (item.no.isEmpty()) ink.text else ink.quiet, top = 0)
        val note = item.no.ifEmpty { item.note }
        if (note.isNotEmpty()) line(note, 13f, top = 1)
        contentDescription = listOf(item.label, if (item.chosen) "selected" else "",
            if (item.no.isEmpty()) "" else "unavailable", note).filter { it.isNotEmpty() }.joinToString(", ")
    }
}
