package com.mohitarora.copyclip

import org.json.JSONObject

/** Settings the desktop hub hands this device through /data/local/tmp/copyclip_conf.json. */
data class ProvisionConf(
    val keyHex: String,
    val hubHost: String,
    val pushPort: Int,
    val deviceName: String,
) {
    // NOTE: The default toString would print the key, so this one leaves it out.
    override fun toString(): String =
        "ProvisionConf(hubHost=$hubHost, pushPort=$pushPort, deviceName=$deviceName)"
}

/** Pure provisioning logic, kept free of Android framework calls so JVM unit tests cover it. */
object ConfProvisioning {
    const val CONF_PATH = "/data/local/tmp/copyclip_conf.json"
    const val MIN_KEY_LENGTH = 32

    /** Same rule SettingsStore.keyBytesOrNull applies: the trimmed key text is at least 32 characters. */
    fun isValidKey(keyHex: String): Boolean = keyHex.trim().length >= MIN_KEY_LENGTH

    /** Parses the hub's conf JSON. Returns null for blank, malformed or keyless input. */
    fun parse(text: String?): ProvisionConf? {
        if (text.isNullOrBlank()) return null
        return try {
            val json = JSONObject(text)
            val keyHex = json.optString("key_hex", "")
            if (keyHex.isBlank()) return null
            ProvisionConf(
                keyHex = keyHex,
                hubHost = json.optString("hub_host", ""),
                pushPort = json.optInt("push_port", SettingsStore.DEFAULT_PUSH_PORT),
                deviceName = json.optString("device_name", "pixel"),
            )
        } catch (t: Throwable) {
            null
        }
    }

    /**
     * Reads the conf text. The direct read runs first. When it fails, which is the normal case
     * since the file is mode 0600 and owned by the shell UID, the Shizuku read runs as shell.
     */
    fun readConfText(direct: () -> String?, viaShizuku: (() -> String?)?): String? {
        val text = try {
            direct()
        } catch (t: Throwable) {
            null
        }
        if (!text.isNullOrBlank() || viaShizuku == null) return text
        return try {
            viaShizuku()?.takeIf { it.isNotBlank() }
        } catch (t: Throwable) {
            null
        }
    }
}
