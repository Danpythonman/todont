package com.daniel.todont

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint

/**
 * The notification's look: one global icon and color, chosen in Settings.
 * Ported from Note to Self. Stored by name, since resource ids can change
 * between builds.
 */
enum class NotifIcon(val res: Int, val label: String) {
    BELL(R.drawable.ic_r_bell, "Bell"),
    ALARM(R.drawable.ic_r_alarm, "Alarm clock"),
    CHECK(R.drawable.ic_r_check, "Check"),
    STAR(R.drawable.ic_r_star, "Star"),
    HEART(R.drawable.ic_r_heart, "Heart"),
    WARNING(R.drawable.ic_r_warning, "Warning"),
    HOME(R.drawable.ic_r_home, "Home"),
    WORK(R.drawable.ic_r_work, "Work"),
    SCHOOL(R.drawable.ic_r_school, "School"),
    CALENDAR(R.drawable.ic_r_calendar, "Calendar"),
    PHONE(R.drawable.ic_r_phone, "Phone"),
    CART(R.drawable.ic_r_cart, "Cart"),
    FOOD(R.drawable.ic_r_food, "Food"),
    CAR(R.drawable.ic_r_car, "Car"),
    FITNESS(R.drawable.ic_r_fitness, "Fitness"),
    IDEA(R.drawable.ic_r_idea, "Idea");

    companion object {
        fun from(name: String?) = entries.firstOrNull { it.name == name } ?: BELL
    }
}

/** Note to Self's palette. */
enum class NotifColor(val argb: Int, val label: String) {
    TEAL(0xFF00796B.toInt(), "Teal"),
    BLUE(0xFF1565C0.toInt(), "Blue"),
    INDIGO(0xFF3949AB.toInt(), "Indigo"),
    PURPLE(0xFF7B1FA2.toInt(), "Purple"),
    PINK(0xFFC2185B.toInt(), "Pink"),
    RED(0xFFD32F2F.toInt(), "Red"),
    ORANGE(0xFFEF6C00.toInt(), "Orange"),
    AMBER(0xFFF9A825.toInt(), "Amber"),
    GREEN(0xFF2E7D32.toInt(), "Green"),
    BROWN(0xFF5D4037.toInt(), "Brown");

    companion object {
        fun from(name: String?) = entries.firstOrNull { it.name == name } ?: RED
    }
}

object Look {
    private fun prefs(ctx: Context) = ctx.getSharedPreferences("look", Context.MODE_PRIVATE)

    fun icon(ctx: Context) = NotifIcon.from(prefs(ctx).getString("icon", null))
    fun color(ctx: Context) = NotifColor.from(prefs(ctx).getString("color", null))

    fun set(ctx: Context, icon: NotifIcon, color: NotifColor) {
        prefs(ctx).edit().putString("icon", icon.name).putString("color", color.name).apply()
    }

    /** A colored circle with the icon in white: the notification's large icon. */
    fun badge(ctx: Context, size: Int = 192): Bitmap {
        val bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = color(ctx).argb }
        canvas.drawCircle(size / 2f, size / 2f, size / 2f, paint)
        val pad = (size * 0.22f).toInt()
        ctx.getDrawable(icon(ctx).res)?.mutate()?.apply {
            setTint(0xFFFFFFFF.toInt())
            setBounds(pad, pad, size - pad, size - pad)
            draw(canvas)
        }
        return bmp
    }
}
