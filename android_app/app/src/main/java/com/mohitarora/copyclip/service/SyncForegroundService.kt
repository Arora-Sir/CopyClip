package com.mohitarora.copyclip.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.io.File
import com.mohitarora.copyclip.ConfProvisioning
import com.mohitarora.copyclip.MainActivity
import com.mohitarora.copyclip.SendClipActivity
import com.mohitarora.copyclip.SettingsStore
import com.mohitarora.copyclip.shizuku.ShizukuManager

data class SyncState(
    val shizukuAlive: Boolean = false,
    val permissionGranted: Boolean = false,
    val bridgeRunning: Boolean = false,
    val bridgeStatus: String = "not started",
    val port: Int = SettingsStore.DEFAULT_PORT,
    val isProvisioned: Boolean = false,
    val autoSyncEnabled: Boolean = true,
)

/**
 * Foreground service, started at boot (see BootReceiver) or from MainActivity. Owns the one
 * long-lived Shizuku UserService binding and its bridge, and republishes state via a
 * StateFlow the UI observes -- kept as a companion-object singleton flow rather than a bound
 * service interface, since there is exactly one of these per device and the UI only ever
 * needs to *observe*, never call into it directly (all actual commands go through
 * ShizukuManager, which owns the AIDL binder).
 *
 * NOTE: BOOT_COMPLETED is exempt from the Android 12 background start restriction.
 * NOTE: Android 15 also blocks some service types at boot, dataSync among them, so the type is connectedDevice.
 * NOTE: A refused foreground start is logged and stops the service instead of crashing the process.
 */
class SyncForegroundService : Service() {

    companion object {
        // A new id, not a renamed "copyclip_sync": once a channel exists on-device, Android
        // ignores any importance change from createNotificationChannel() on a later app
        // update, by design, the user is assumed to have already made their own choice for
        // that channel id. A new id is the only way code can actually raise it. The old
        // "copyclip_sync" channel is left orphaned on any device that already had it,
        // harmless, just an unused entry in Settings.
        private const val CHANNEL_ID = "copyclip_sync_v2"
        private const val NOTIFICATION_ID = 1
        private const val POLL_MS = 4000L

        private val _state = MutableStateFlow(SyncState())
        val state: StateFlow<SyncState> = _state.asStateFlow()
    }

    private lateinit var settings: SettingsStore
    private var pollThread: Thread? = null
    @Volatile private var running = false
    // Sticky once set: retrying startBridge() against the same root-mode Shizuku would just
    // repeat the same refusal forever. Cleared only by a fresh app process (e.g. after the
    // user actually reconfigures Shizuku and reopens the app), not by this loop itself.
    @Volatile private var rootRefusalReason: String? = null
    @Volatile private var lastProcessedConfMtime = 0L
    @Volatile private var lastConfHash = 0
    private var uidRefusalLogged = false

    override fun onCreate() {
        super.onCreate()
        settings = SettingsStore(this)
        createChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // NOTE: A service that is already running keeps running, so only a refused first start stops here.
        if (!startForegroundCompat() && pollThread == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        if (pollThread == null) {
            running = true
            pollThread = Thread({ runLoop() }, "copyclip-sync-service").apply {
                isDaemon = true
                start()
            }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        running = false
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    // -- main loop: boot-race-safe binder wait, bind once, poll status forever -------------

    private fun runLoop() {
        // android-mastery's documented boot-startup race: this service can start before
        // Shizuku's own binder is ready. Poll rather than assume.
        val deadline = System.currentTimeMillis() + 30_000L
        while (running && !ShizukuManager.isBinderAlive() && System.currentTimeMillis() < deadline) {
            Thread.sleep(500)
        }

        ShizukuManager.init {
            rootRefusalReason = null
            publishState()
        }

        var bound = false
        // NOTE: The UserService is bound even before a key exists, because reading the 0600 conf file needs it.
        // NOTE: The bridge itself starts only once a key is present, which bridgeStarted tracks.
        var bridgeStarted = false
        while (running) {
            provisionFromConf()

            if (ShizukuManager.service == null) {
                bound = false
                bridgeStarted = false
            }
            publishState()
            val uidRefusal = shizukuUidRefusal()
            if (uidRefusal != null && !uidRefusalLogged) {
                uidRefusalLogged = true
                Log.w("CopyClip", "not binding: $uidRefusal")
            }
            // NOTE: Binding through a root Shizuku starts an app process as root, so only a shell Shizuku is bound.
            if (!bound && ShizukuManager.hasPermission() && rootRefusalReason == null &&
                ShizukuManager.serverUid() == ShizukuManager.SHELL_UID
            ) {
                bound = true
                ShizukuManager.bind(packageName) { service ->
                    if (service == null) bound = false
                    publishState()
                }
            }
            val service = ShizukuManager.service
            val key = settings.keyBytesOrNull()
            if (service != null && key != null && !bridgeStarted && rootRefusalReason == null) {
                bridgeStarted = true
                try {
                    val dexBytes = assets.open("clipbridge.dex").readBytes()
                    val started = service.startBridge(settings.port, key, dexBytes)
                    if (!started) {
                        // NOTE: This covers the root UID refusal from requireShellUid() and any other startup failure.
                        // NOTE: getBridgeStatus() still answers here because ClipBridgeService keeps its process alive for it.
                        val reason = service.bridgeStatus
                        if (reason.startsWith("refused:")) {
                            rootRefusalReason = reason
                            Log.e("CopyClip", "stopping: $reason")
                        }
                        // NOTE: destroy() ends the remote process, so the call itself can throw.
                        runCatching { service.destroy() }
                        bound = false
                        bridgeStarted = false
                    }
                } catch (t: Throwable) {
                    Log.w("CopyClip", "bridge start failed", t)
                    bound = false
                    bridgeStarted = false
                }
                publishState()
            }
            Thread.sleep(POLL_MS)
        }
    }

    /**
     * Applies the hub's conf file. The direct read works only where the file is readable by
     * this app's UID. The hub writes it with mode 0600 as the shell UID, so the normal path is
     * the Shizuku UserService read. The file is never deleted here because ClipBridge reloads
     * it on start. Never log the key.
     */
    private fun provisionFromConf() {
        val confFile = File(ConfProvisioning.CONF_PATH)
        // NOTE: lastModified() is 0 when this UID cannot stat the file, so only a real mtime gates the read.
        val mtime = confFile.lastModified()
        if (mtime > 0L && mtime == lastProcessedConfMtime) return
        val service = ShizukuManager.service
        val text = ConfProvisioning.readConfText(
            direct = { confFile.readText() },
            viaShizuku = service?.let { s -> { s.readConf() } },
        ) ?: return
        if (mtime > 0L) lastProcessedConfMtime = mtime
        val hash = text.hashCode()
        if (hash == lastConfHash) return
        lastConfHash = hash
        val conf = ConfProvisioning.parse(text)
        if (conf == null) {
            Log.w("CopyClip", "Auto-provision file has no usable key")
            return
        }
        if (settings.hmacKeyHex != conf.keyHex || settings.hubHost != conf.hubHost
            || settings.port != conf.pushPort || settings.deviceName != conf.deviceName) {
            settings.saveFromConf(conf.keyHex, conf.hubHost, conf.pushPort, conf.deviceName)
            Log.i("CopyClip", "Auto-provisioned configuration from desktop hub")
        }
    }

    private fun formatNotificationStatus(status: String): String = when {
        !settings.autoSyncEnabled -> "Sync paused"
        status.startsWith("client") -> "Connected to desktop hub"
        status.startsWith("listening") -> "Listening on port ${settings.port}"
        status.startsWith("refused:") -> "Syncing via laptop (Wireless ADB)"
        status == "not started" -> if (settings.isProvisioned) "Syncing via laptop (Wireless ADB)" else "Syncing via laptop (Wireless ADB)"
        else -> status
    }

    /** Non null while Shizuku runs as anything other than the shell user, root included. */
    private fun shizukuUidRefusal(): String? {
        val uid = ShizukuManager.serverUid()
        if (uid == -1 || uid == ShizukuManager.SHELL_UID) return null
        return "refused: Shizuku runs as uid $uid, not shell (${ShizukuManager.SHELL_UID})"
    }

    private fun publishState() {
        val status = shizukuUidRefusal() ?: rootRefusalReason ?: try {
            ShizukuManager.service?.bridgeStatus ?: "not started"
        } catch (t: Throwable) {
            "error: ${t.message}"
        }
        _state.value = SyncState(
            shizukuAlive = ShizukuManager.isBinderAlive(),
            permissionGranted = ShizukuManager.hasPermission(),
            bridgeRunning = status.startsWith("listening") || status.startsWith("client"),
            bridgeStatus = status,
            port = settings.port,
            isProvisioned = settings.isProvisioned,
            autoSyncEnabled = settings.autoSyncEnabled,
        )
        updateNotification(formatNotificationStatus(status))
    }

    private var lastNotificationText: String? = null

    // -- notification -----------------------------------------------------------------------

    private fun createChannel() {
        val mgr = getSystemService(NotificationManager::class.java)
        // DEFAULT, not LOW: LOW is what made this collapse into the shade's quiet/minimized
        // section, needing a swipe to reveal the Send Clip action at all. DEFAULT sorts
        // higher and shows expanded (actions visible) without that swipe.
        // Deliberately not HIGH/MAX: those add a heads-up popup banner on every post, and
        // this notification updates on every poll tick (every few seconds, see POLL_MS) plus
        // every state change, a banner interrupting the screen that often would make the
        // phone unusable for anything else. DEFAULT plus setOnlyAlertOnce (below) is the
        // actual fix for "hard to find", HIGH/MAX solves a different problem this doesn't have.
        val channel = NotificationChannel(
            CHANNEL_ID, "CopyClip sync", NotificationManager.IMPORTANCE_DEFAULT
        ).apply { description = "Shows whether clipboard sync is connected" }
        mgr.createNotificationChannel(channel)
    }

    private fun buildNotification(text: String): Notification {
        val openIntent = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE
        )
        // Manual fallback for devices background sync can't reach (see SendClipActivity's
        // own doc comment) -- always shown, not just when the bridge is down, so it works
        // as a one-tap "just in case" on any device, not only pixel.
        val sendClipIntent = PendingIntent.getActivity(
            this, 1, Intent(this, SendClipActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("CopyClip")
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setSmallIcon(android.R.drawable.ic_menu_share)
            .setContentIntent(openIntent)
            .addAction(android.R.drawable.ic_menu_share, "Send Clip", sendClipIntent)
            .setOngoing(true)
            .setShowWhen(false)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            // Correct metadata regardless of any other effect: this genuinely is an ongoing
            // background-service status notification, not a generic alert.
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setOnlyAlertOnce(true)
            .build()
    }

    /** Returns false when Android refuses the foreground start, which must not crash the process. */
    private fun startForegroundCompat(): Boolean {
        val initialText = "Starting..."
        lastNotificationText = initialText
        val notification = buildNotification(initialText)
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(
                    NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
                )
            } else {
                startForeground(NOTIFICATION_ID, notification)
            }
            true
        } catch (e: IllegalStateException) {
            Log.w("CopyClip", "Android refused the foreground service start", e)
            false
        } catch (e: SecurityException) {
            Log.w("CopyClip", "Android refused the foreground service start", e)
            false
        }
    }

    private fun updateNotification(status: String) {
        if (status == lastNotificationText) return
        lastNotificationText = status
        val mgr = getSystemService(NotificationManager::class.java)
        mgr.notify(NOTIFICATION_ID, buildNotification(status))
    }
}
