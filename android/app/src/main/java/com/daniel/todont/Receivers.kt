package com.daniel.todont

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * The next notification's alarm went off; also reboots, app updates and
 * clock or time zone changes, all of which can leave alarms stale.
 */
class AlarmReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        Core.open(context)
        if (intent.action == Intent.ACTION_TIMEZONE_CHANGED) Core.refreshTimeZone()
        Notify.refresh(context)
        if (intent.action == Intent.ACTION_MY_PACKAGE_REPLACED) {
            SyncJob.schedule(context)
            // Distributors expect a fresh registration after an update.
            Push.register(context)
        }
    }
}

/** Swipes and the Done button on reminders. */
class ActionReceiver : BroadcastReceiver() {
    companion object {
        const val DISMISSED = "com.daniel.todont.DISMISSED"
        const val DONE = "com.daniel.todont.DONE"
    }

    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getLongExtra(Notify.EXTRA_ID, -1)
        when (intent.action) {
            DISMISSED -> Notify.restore(context, id)
            DONE -> {
                Notify.done(context, id)
                // Tell the server, like any other change; keep the process
                // alive until that's done.
                val pending = goAsync()
                Sync.inBackground(context) { pending.finish() }
            }
        }
    }
}
