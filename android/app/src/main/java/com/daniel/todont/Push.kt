package com.daniel.todont

import android.app.Activity
import android.app.BroadcastOptions
import android.app.PendingIntent
import android.app.Service
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Binder
import android.os.Build
import android.os.IBinder
import java.util.UUID

/**
 * "Sync now" pushes through UnifiedPush, so changes made elsewhere reach
 * the phone in seconds. A hand-written connector (UnifiedPush spec
 * AND_3.1.0) instead of the connector library, which needs AndroidX.
 *
 * The server's push carries nothing but "sync now"; any message just
 * starts a sync, so its content is never read. See docs/android.md for
 * why it isn't Web Push encrypted.
 */
object Push {
    private const val REGISTER = "org.unifiedpush.android.distributor.REGISTER"
    private const val UNREGISTER = "org.unifiedpush.android.distributor.UNREGISTER"
    private const val ACK = "org.unifiedpush.android.distributor.MESSAGE_ACK"
    const val NEW_ENDPOINT = "org.unifiedpush.android.connector.NEW_ENDPOINT"
    const val MESSAGE = "org.unifiedpush.android.connector.MESSAGE"
    const val UNREGISTERED = "org.unifiedpush.android.connector.UNREGISTERED"
    const val FAILED = "org.unifiedpush.android.connector.REGISTRATION_FAILED"
    const val LINK_REQUEST = 7

    fun prefs(ctx: Context) = ctx.getSharedPreferences("push", Context.MODE_PRIVATE)

    fun distributor(ctx: Context): String? = prefs(ctx).getString("distributor", null)
    fun endpoint(ctx: Context): String? = prefs(ctx).getString("endpoint", null)

    private fun token(ctx: Context): String = prefs(ctx).getString("token", null)
        ?: UUID.randomUUID().toString().also { prefs(ctx).edit().putString("token", it).apply() }

    fun tokenMatches(ctx: Context, intent: Intent) =
        intent.getStringExtra("token").let { it != null && it == prefs(ctx).getString("token", null) }

    /**
     * Asks the user's distributor (e.g. the ntfy app) to link with this
     * app: it opens the distributor's link screen, whose result names it.
     * Returns false if no distributor is installed.
     */
    fun link(activity: Activity): Boolean {
        val i = Intent(Intent.ACTION_VIEW, Uri.parse("unifiedpush://link"))
        if (i.resolveActivity(activity.packageManager) != null) {
            activity.startActivityForResult(i, LINK_REQUEST)
            return true
        }
        // Distributors from before the link screen: use the only one there is.
        val found = activity.packageManager
            .queryBroadcastReceivers(Intent(REGISTER), 0)
            .map { it.activityInfo.packageName }
            .distinct()
            .filter { it != activity.packageName }
        if (found.size != 1) return false
        linked(activity, found[0])
        return true
    }

    /** The link screen's answer: its `pi` names the distributor. */
    fun onLinkResult(ctx: Context, resultCode: Int, data: Intent?): Boolean {
        if (resultCode != Activity.RESULT_OK) return false
        val pi = if (Build.VERSION.SDK_INT >= 33) {
            data?.getParcelableExtra("pi", PendingIntent::class.java)
        } else {
            @Suppress("DEPRECATION") data?.getParcelableExtra("pi")
        }
        val pkg = pi?.creatorPackage ?: return false
        linked(ctx, pkg)
        return true
    }

    private fun linked(ctx: Context, pkg: String) {
        prefs(ctx).edit().putString("distributor", pkg).apply()
        register(ctx)
    }

    /** (Re-)registers with the linked distributor; it answers NEW_ENDPOINT. */
    fun register(ctx: Context) {
        val pkg = distributor(ctx) ?: return
        send(ctx, Intent(REGISTER).setPackage(pkg)
            .putExtra("token", token(ctx))
            .putExtra("message", "todont sync")
            // AND_1/2 distributors read the app's package from here.
            .putExtra("application", ctx.packageName))
    }

    /** Stops pushes and forgets the distributor. */
    fun unlink(ctx: Context) {
        distributor(ctx)?.let { send(ctx, Intent(UNREGISTER).setPackage(it).putExtra("token", token(ctx))) }
        forget(ctx)
    }

    /** Drops the endpoint and token (the spec wants a new token afterwards). */
    fun forget(ctx: Context) {
        prefs(ctx).edit().clear().apply()
        Core.open(ctx)
        Core.request("set_push", "endpoint" to null)
    }

    fun newEndpoint(ctx: Context, endpoint: String) {
        prefs(ctx).edit().putString("endpoint", endpoint).apply()
        Core.open(ctx)
        // Sent to the server with the next sync.
        Core.request("set_push", "endpoint" to endpoint)
    }

    fun ack(ctx: Context, intent: Intent) {
        val id = intent.getStringExtra("id") ?: return
        val pkg = distributor(ctx) ?: return
        send(ctx, Intent(ACK).setPackage(pkg).putExtra("token", token(ctx)).putExtra("id", id))
    }

    /**
     * Proves which app is asking: Android 14+ shares the sender's identity
     * with the broadcast; older versions carry an immutable PendingIntent
     * (to the spec's dummy app) whose creator is this app.
     */
    private fun send(ctx: Context, intent: Intent) {
        val pi = PendingIntent.getBroadcast(
            ctx, 0, Intent().setPackage("org.unifiedpush.dummy_app"), PendingIntent.FLAG_IMMUTABLE,
        )
        intent.putExtra("pi", pi)
        if (Build.VERSION.SDK_INT >= 34) {
            val opts = BroadcastOptions.makeBasic().setShareIdentityEnabled(true)
            ctx.sendBroadcast(intent, null, opts.toBundle())
        } else {
            ctx.sendBroadcast(intent)
        }
    }
}

/** Broadcasts from the distributor. */
class PushReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        // Unknown tokens are someone else's, or stale: ignore them.
        if (!Push.tokenMatches(context, intent)) return
        when (intent.action) {
            Push.NEW_ENDPOINT -> {
                Push.ack(context, intent)
                val endpoint = intent.getStringExtra("endpoint") ?: return
                Push.newEndpoint(context, endpoint)
                syncThenFinish(context)
            }
            Push.MESSAGE -> {
                Push.ack(context, intent)
                syncThenFinish(context)
            }
            Push.UNREGISTERED, Push.FAILED -> Push.forget(context)
        }
    }

    private fun syncThenFinish(context: Context) {
        val pending = goAsync()
        Sync.inBackground(context) { pending.finish() }
    }
}

/**
 * The distributor binds here briefly before delivering a message, which
 * lets the app run in the foreground long enough to sync (spec: the
 * RAISE_TO_FOREGROUND service). Binding is all it needs.
 */
class PushService : Service() {
    override fun onBind(intent: Intent?): IBinder = Binder()
}

/**
 * The fallback when pushes don't arrive (none set up, distributor killed,
 * network blip): a sync every 30 minutes while online.
 */
class SyncJob : JobService() {
    companion object {
        private const val ID = 1

        fun schedule(ctx: Context) {
            val js = ctx.getSystemService(JobScheduler::class.java)
            if (js.getPendingJob(ID) != null) return
            js.schedule(
                JobInfo.Builder(ID, ComponentName(ctx, SyncJob::class.java))
                    .setPeriodic(30 * 60 * 1000L)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setPersisted(true)
                    .build()
            )
        }
    }

    override fun onStartJob(params: JobParameters): Boolean {
        if (!Settings.configured(this)) return false
        Sync.inBackground(this) { jobFinished(params, false) }
        return true
    }

    override fun onStopJob(params: JobParameters) = true
}
