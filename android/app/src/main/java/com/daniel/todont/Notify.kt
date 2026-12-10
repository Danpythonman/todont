package com.daniel.todont

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import org.json.JSONObject

/**
 * The phone's own reminders. The core decides what's due and when
 * (todont_core::schedule, the same rules as the server's ntfy notifier);
 * this shows them and sets one exact alarm for the next.
 *
 * - **Reminders** break through Do Not Disturb (once DND access is granted)
 *   and are sticky: swiping one away re-posts it at once, so only Done
 *   clears it. The notification-handling code is ported from Note to Self,
 *   where it was tested on the phone.
 * - **Nags** re-alert the same notification ("Overdue by 30m") on a channel
 *   that respects Do Not Disturb.
 *
 * Nothing here keeps state: what should be showing is derived from the
 * core each time (open tasks notified for their current due time), so a
 * sync, edit or reboot only has to call [refresh].
 */
object Notify {
    /** Created only once DND access is granted (see [reminderChannel]). */
    private const val CH_REMINDER_DND = "reminders_dnd"
    private const val CH_REMINDER = "reminders"
    private const val CH_NAG = "nags"

    const val EXTRA_ID = "task_id"

    private fun nm(ctx: Context) = ctx.getSystemService(NotificationManager::class.java)

    fun canPost(ctx: Context) = nm(ctx).areNotificationsEnabled()
    fun hasDndAccess(ctx: Context) = nm(ctx).isNotificationPolicyAccessGranted

    /**
     * Brings everything in line with the tasks: shows what's due, removes
     * notifications for tasks done, deleted or rescheduled (maybe on
     * another device), restores sticky ones that went missing (reboot,
     * force stop), and sets the next alarm. Safe from any thread.
     */
    @Synchronized
    fun refresh(ctx: Context) {
        Core.open(ctx)
        val due = Core.arr("notifications_due")
        for (i in 0 until due.length()) {
            val n = due.getJSONObject(i)
            post(ctx, n, alert = true)
            Core.request("record_notified", "id" to n.getLong("id"))
        }
        val showing = Core.arr("showing")
        val wanted = (0 until showing.length()).map { showing.getJSONObject(it) }
        val active = nm(ctx).activeNotifications.map { it.id }.toSet()
        for (id in active) {
            if (wanted.none { it.getLong("id").toInt() == id }) nm(ctx).cancel(id)
        }
        for (n in wanted) {
            if (n.getLong("id").toInt() !in active) post(ctx, n, alert = false)
        }
        setAlarm(ctx)
    }

    /** Re-posts what's showing, quietly, e.g. after the look changed. */
    @Synchronized
    fun repaint(ctx: Context) {
        Core.open(ctx)
        val showing = Core.arr("showing")
        for (i in 0 until showing.length()) post(ctx, showing.getJSONObject(i), alert = false)
    }

    /** Called when a sticky reminder was swiped away: put it straight back. */
    fun restore(ctx: Context, id: Long) {
        Core.open(ctx)
        val showing = Core.arr("showing")
        for (i in 0 until showing.length()) {
            val n = showing.getJSONObject(i)
            if (n.getLong("id") == id) post(ctx, n, alert = false)
        }
    }

    /** The Done button. */
    fun done(ctx: Context, id: Long) {
        Core.open(ctx)
        // Cancelling from the app doesn't trigger the delete intent.
        nm(ctx).cancel(id.toInt())
        try {
            Core.request("done", "id" to id, "done" to true)
        } catch (e: CoreException) {
            // Deleted meanwhile, e.g. on another device: nothing to do.
        }
        refresh(ctx)
    }

    /** A sample reminder, to check how it looks and sounds. */
    fun test(ctx: Context) {
        val n = JSONObject()
            .put("id", Int.MAX_VALUE.toLong())
            .put("title", "Test reminder")
            .put("text", "This is how todont reminders look.")
            .put("nag", false)
        post(ctx, n, alert = true, sticky = false)
    }

    private fun setAlarm(ctx: Context) {
        val am = ctx.getSystemService(AlarmManager::class.java)
        val pi = alarmIntent(ctx)
        val at = Core.request("next_alarm") as? Number
        if (at == null) {
            am.cancel(pi)
            return
        }
        val ms = at.toLong() * 1000
        // USE_EXACT_ALARM is granted automatically on Android 13+.
        if (Build.VERSION.SDK_INT < 31 || am.canScheduleExactAlarms()) {
            am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, ms, pi)
        } else {
            am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, ms, pi)
        }
    }

    private fun alarmIntent(ctx: Context): PendingIntent = PendingIntent.getBroadcast(
        ctx, 0, Intent(ctx, AlarmReceiver::class.java),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    /**
     * Channel settings can't change after creation. A DND-bypassing channel
     * created without DND access silently loses the bypass flag for good,
     * so the bypassing channel is only created once access is granted, and
     * until then reminders use a plain high-importance one.
     */
    private fun reminderChannel(ctx: Context): String {
        val nm = nm(ctx)
        val dnd = nm.isNotificationPolicyAccessGranted
        val id = if (dnd) CH_REMINDER_DND else CH_REMINDER
        if (nm.getNotificationChannel(id) == null) {
            val name = if (dnd) "Reminders (break through Do Not Disturb)" else "Reminders"
            nm.createNotificationChannel(
                NotificationChannel(id, name, NotificationManager.IMPORTANCE_HIGH).apply {
                    description = "When a task comes due. Stays until you mark the task done."
                    setBypassDnd(dnd)
                }
            )
        }
        return id
    }

    private fun nagChannel(ctx: Context): String {
        if (nm(ctx).getNotificationChannel(CH_NAG) == null) {
            nm(ctx).createNotificationChannel(
                NotificationChannel(CH_NAG, "Nags", NotificationManager.IMPORTANCE_HIGH).apply {
                    description = "Repeats while a task is overdue. Respects Do Not Disturb."
                }
            )
        }
        return CH_NAG
    }

    private fun broadcast(ctx: Context, action: String, id: Long, req: Int) = PendingIntent.getBroadcast(
        ctx, id.toInt() * 4 + req,
        Intent(ctx, ActionReceiver::class.java).setAction(action).putExtra(EXTRA_ID, id),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    /**
     * Shows [n] (from the core: id, title, text, nag). [alert] makes it
     * sound and pop up; restoring after a swipe or reboot doesn't.
     */
    private fun post(ctx: Context, n: JSONObject, alert: Boolean, sticky: Boolean = true) {
        if (!canPost(ctx)) return
        val id = n.getLong("id")
        val nag = n.optBoolean("nag")
        val channel = if (nag) nagChannel(ctx) else reminderChannel(ctx)
        val open = PendingIntent.getActivity(
            ctx, id.toInt(),
            Intent(ctx, EditActivity::class.java)
                .putExtra(EditActivity.EXTRA_ID, id)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val color = Look.color(ctx).argb
        val b = Notification.Builder(ctx, channel)
            .setSmallIcon(Look.icon(ctx).res)
            .setColor(color)
            .setLargeIcon(Look.badge(ctx))
            // A group of its own stops Android 14 from bundling reminders.
            .setGroup("task_$id")
            .setContentTitle(n.getString("title"))
            .setContentText(n.getString("text"))
            .setCategory(Notification.CATEGORY_REMINDER)
            .setShowWhen(true)
            .setContentIntent(open)
        // What AndroidX's setSilent does: a member of its own group that
        // only alerts for a summary, which never comes, makes no sound.
        if (!alert) b.setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY)
        if (sticky) {
            // Ongoing keeps it out of "Clear all"; the delete intent puts it
            // back after a swipe. Tapping opens the task without clearing it.
            b.setOngoing(true).setAutoCancel(false)
                .setDeleteIntent(broadcast(ctx, ActionReceiver.DISMISSED, id, 1))
                .addAction(
                    Notification.Action.Builder(null, "Done", broadcast(ctx, ActionReceiver.DONE, id, 2))
                        .build()
                )
        } else {
            b.setAutoCancel(true)
        }
        nm(ctx).notify(id.toInt(), b.build())
    }
}
