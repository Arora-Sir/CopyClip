package com.mohitarora.copyclip.service

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.content.ContextCompat
import com.mohitarora.copyclip.SettingsStore

/**
 * Starts the sync service after a boot. A real boot is exempt from the Android 12 background start restriction.
 *
 * NOTE: Android 15 also blocks some service types at boot, so SyncForegroundService declares connectedDevice.
 * NOTE: Android 15 and newer send BOOT_COMPLETED again when the app leaves the force stopped state.
 * NOTE: That second broadcast can arrive with no exemption, so a refused start is logged instead of crashing the process.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED) return
        if (!SettingsStore(context).autoStartEnabled) return
        try {
            ContextCompat.startForegroundService(
                context, Intent(context, SyncForegroundService::class.java)
            )
        } catch (e: IllegalStateException) {
            Log.w("CopyClip", "Android refused the foreground service start", e)
        }
    }
}
