package com.daniel.todont

import android.content.Context
import android.util.AttributeSet
import android.view.ViewGroup
import android.widget.TextView

/**
 * A wrapping row of choices, one selected ("default", "off", "15m", …):
 * the remind and nag pickers. The platform has no flow layout without
 * AndroidX, and this is all it needs.
 */
class Choices(ctx: Context, attrs: AttributeSet?) : ViewGroup(ctx, attrs) {
    private val gap = (6 * resources.displayMetrics.density).toInt()

    var selected = 0
        set(value) {
            field = value
            for (i in 0 until childCount) getChildAt(i).isSelected = i == value
        }

    fun setLabels(labels: List<String>) {
        removeAllViews()
        labels.forEachIndexed { i, label ->
            val chip = TextView(context, null, 0, R.style.Td_Chip)
            chip.text = label
            chip.isClickable = true
            chip.setOnClickListener { selected = i }
            addView(chip, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT))
        }
        selected = selected.coerceIn(0, maxOf(0, labels.size - 1))
    }

    override fun onMeasure(widthSpec: Int, heightSpec: Int) {
        val max = MeasureSpec.getSize(widthSpec) - paddingLeft - paddingRight
        var x = 0
        var y = 0
        var row = 0
        for (i in 0 until childCount) {
            val c = getChildAt(i)
            c.measure(MeasureSpec.makeMeasureSpec(max, MeasureSpec.AT_MOST), MeasureSpec.UNSPECIFIED)
            if (x > 0 && x + c.measuredWidth > max) {
                x = 0
                y += row + gap
                row = 0
            }
            x += c.measuredWidth + gap
            row = maxOf(row, c.measuredHeight)
        }
        setMeasuredDimension(
            MeasureSpec.getSize(widthSpec),
            resolveSize(y + row + paddingTop + paddingBottom, heightSpec),
        )
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val max = r - l - paddingLeft - paddingRight
        var x = 0
        var y = 0
        var row = 0
        for (i in 0 until childCount) {
            val c = getChildAt(i)
            if (x > 0 && x + c.measuredWidth > max) {
                x = 0
                y += row + gap
                row = 0
            }
            c.layout(paddingLeft + x, paddingTop + y, paddingLeft + x + c.measuredWidth, paddingTop + y + c.measuredHeight)
            x += c.measuredWidth + gap
            row = maxOf(row, c.measuredHeight)
        }
    }
}
