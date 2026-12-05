package com.mohitarora.copyclip.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import com.mohitarora.copyclip.service.SyncState
import com.mohitarora.copyclip.ui.theme.StatusConnected
import com.mohitarora.copyclip.ui.theme.StatusError
import com.mohitarora.copyclip.ui.theme.StatusWaiting

private sealed class Status(val label: String, val color: @Composable () -> Color) {
    object Connected : Status("Connected", { StatusConnected })
    object Waiting : Status("Waiting for hub", { StatusWaiting })
    object WirelessAdb : Status("Wireless ADB active", { StatusConnected })
    object ManualOnly : Status("Manual sync ready", { StatusWaiting })
    object Paused : Status("Sync paused", { StatusWaiting })
    object NotReady : Status("Not set up", { StatusError })
}

private fun statusOf(state: SyncState): Status = when {
    !state.autoSyncEnabled -> Status.Paused
    state.bridgeStatus.startsWith("client") -> Status.Connected
    state.bridgeRunning && state.bridgeStatus != "not started" && !state.bridgeStatus.startsWith("refused:") -> Status.Waiting
    state.bridgeStatus == "not started" || state.bridgeStatus.startsWith("refused:") -> Status.WirelessAdb
    !state.shizukuAlive || !state.permissionGranted -> Status.NotReady
    else -> Status.WirelessAdb
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MainScreen(
    state: SyncState,
    deviceName: String,
    hubHost: String,
    onToggleAutoSync: (Boolean) -> Unit,
    onGrantShizuku: () -> Unit,
    onSendClip: () -> Unit,
    onSaveManualKey: (keyHex: String, host: String) -> Boolean,
) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("CopyClip", fontWeight = FontWeight.SemiBold) },
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = MaterialTheme.colorScheme.background,
                ),
            )
        },
        containerColor = MaterialTheme.colorScheme.background,
    ) { padding ->
        Column(
            modifier = Modifier
                .padding(padding)
                .padding(horizontal = 20.dp)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Spacer(Modifier.height(4.dp))
            DeviceStatusCard(state, deviceName, hubHost, onToggleAutoSync)
            ShizukuCard(state, onGrantShizuku)
            SendClipCard(onSendClip)
            ManualKeyCard(state.isProvisioned, hubHost, onSaveManualKey)
            Spacer(Modifier.height(24.dp))
        }
    }
}

@Composable
private fun DeviceStatusCard(
    state: SyncState,
    deviceName: String,
    hubHost: String,
    onToggleAutoSync: (Boolean) -> Unit,
) {
    val status = statusOf(state)
    Card(
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(20.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(48.dp)
                        .background(MaterialTheme.colorScheme.primaryContainer, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        modifier = Modifier
                            .size(16.dp)
                            .background(status.color(), CircleShape),
                    )
                }
                Column(
                    modifier = Modifier
                        .padding(start = 16.dp)
                        .weight(1f)
                ) {
                    Text(
                        text = "This device (${deviceName.ifBlank { "pixel" }})",
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Text(
                        text = status.label,
                        style = MaterialTheme.typography.bodyMedium,
                        color = status.color(),
                    )
                }
                Switch(
                    checked = state.autoSyncEnabled,
                    onCheckedChange = onToggleAutoSync,
                )
            }

            Spacer(Modifier.height(10.dp))

            Text(
                text = when {
                    !state.autoSyncEnabled ->
                        "Background clipboard synchronization is paused. Tap Send Clip below for manual sync."
                    state.bridgeStatus.startsWith("client") ->
                        "Connected to laptop hub (${hubHost.ifBlank { "100.64.0.1" }}) · Auto-sync active"
                    state.bridgeStatus == "not started" || state.bridgeStatus.startsWith("refused:") ->
                        "Connected to laptop hub (Wireless ADB on port 5555) · Auto-sync active"
                    else -> "port ${state.port} · ${state.bridgeStatus}"
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun ShizukuCard(state: SyncState, onGrantShizuku: () -> Unit) {
    if (state.shizukuAlive && state.permissionGranted) return
    Card(
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(20.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    Icons.Filled.Warning,
                    contentDescription = null,
                    tint = StatusWaiting,
                    modifier = Modifier.size(20.dp),
                )
                Text(
                    text = if (!state.shizukuAlive) "Shizuku is not running"
                    else "Shizuku access not granted",
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.padding(start = 10.dp),
                )
            }
            Text(
                text = if (!state.shizukuAlive)
                    "Open the Shizuku app and start it (ADB pairing or root), then come back."
                else "CopyClip needs Shizuku's privileged access to read and write the clipboard in the background.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 6.dp),
            )
            if (state.shizukuAlive && !state.permissionGranted) {
                Button(
                    onClick = onGrantShizuku,
                    modifier = Modifier.padding(top = 12.dp),
                ) { Text("Grant Shizuku access") }
            }
        }
    }
}

@Composable
private fun SendClipCard(onSendClip: () -> Unit) {
    Card(
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(20.dp)) {
            Text(
                "Send Clip",
                style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Text(
                "Manual one-tap push of this device's current clipboard to the laptop " +
                    "and the rest of the mesh. Works instantly from here or the persistent notification.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, bottom = 12.dp),
            )
            Button(onClick = onSendClip, modifier = Modifier.fillMaxWidth()) {
                Text("Send Clip Now")
            }
        }
    }
}

/** Manual fallback for when the hub's conf file cannot be read, for example without Shizuku. */
@Composable
private fun ManualKeyCard(
    isProvisioned: Boolean,
    hubHost: String,
    onSave: (keyHex: String, host: String) -> Boolean,
) {
    var keyHex by remember { mutableStateOf("") }
    var host by remember { mutableStateOf(hubHost) }
    var message by remember { mutableStateOf<String?>(null) }
    Card(
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(20.dp)) {
            Text(
                "Manual key",
                style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Text(
                if (isProvisioned) "A key is set. Paste a new one only if the laptop's key changed."
                else "Paste the laptop's copyclip.key text if this device did not receive it automatically.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, bottom = 12.dp),
            )
            OutlinedTextField(
                value = keyHex,
                onValueChange = { keyHex = it; message = null },
                label = { Text("Key") },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = host,
                onValueChange = { host = it; message = null },
                label = { Text("Laptop host") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 8.dp),
            )
            message?.let {
                Text(
                    it,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 8.dp),
                )
            }
            Button(
                onClick = {
                    if (onSave(keyHex, host)) {
                        keyHex = ""
                        message = "Saved"
                    } else {
                        message = "The key must be at least 32 characters"
                    }
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 12.dp),
            ) { Text("Save key") }
        }
    }
}

