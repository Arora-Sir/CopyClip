package com.mohitarora.copyclip

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.FileNotFoundException

class ConfProvisioningTest {

    private val key = "0123456789abcdef0123456789abcdef"
    private val confJson =
        """{"key_hex":"$key","hub_host":"hub.example","push_port":9000,"device_name":"tablet"}"""

    private val permissionDenied: () -> String? = {
        throw FileNotFoundException("${ConfProvisioning.CONF_PATH}: open failed: EACCES (Permission denied)")
    }

    @Test
    fun parseReadsAllFields() {
        val conf = ConfProvisioning.parse(confJson)!!
        assertEquals(key, conf.keyHex)
        assertEquals("hub.example", conf.hubHost)
        assertEquals(9000, conf.pushPort)
        assertEquals("tablet", conf.deviceName)
    }

    @Test
    fun parseAppliesDefaults() {
        val conf = ConfProvisioning.parse("""{"key_hex":"$key"}""")!!
        assertEquals("", conf.hubHost)
        assertEquals(SettingsStore.DEFAULT_PUSH_PORT, conf.pushPort)
        assertEquals("pixel", conf.deviceName)
    }

    @Test
    fun parseRejectsMissingKeyAndBadInput() {
        assertNull(ConfProvisioning.parse(null))
        assertNull(ConfProvisioning.parse(""))
        assertNull(ConfProvisioning.parse("not json"))
        assertNull(ConfProvisioning.parse("""{"hub_host":"hub.example"}"""))
        assertNull(ConfProvisioning.parse("""{"key_hex":"  "}"""))
    }

    @Test
    fun toStringNeverContainsKey() {
        assertFalse(ConfProvisioning.parse(confJson)!!.toString().contains(key))
    }

    @Test
    fun unreadableFileWithoutShizukuProvisionsNothing() {
        val text = ConfProvisioning.readConfText(permissionDenied, null)
        assertNull(ConfProvisioning.parse(text))
    }

    @Test
    fun unreadableFileFallsBackToShizukuRead() {
        val text = ConfProvisioning.readConfText(permissionDenied) { confJson }
        assertEquals(key, ConfProvisioning.parse(text)?.keyHex)
    }

    @Test
    fun readableFileSkipsShizuku() {
        var shizukuCalls = 0
        val text = ConfProvisioning.readConfText({ confJson }) { shizukuCalls++; null }
        assertEquals(confJson, text)
        assertEquals(0, shizukuCalls)
    }

    @Test
    fun failingShizukuReadProvisionsNothing() {
        val text = ConfProvisioning.readConfText(permissionDenied) { throw SecurityException("denied") }
        assertNull(text)
    }

    @Test
    fun manualKeyValidationMatchesKeyBytesRule() {
        assertTrue(ConfProvisioning.isValidKey(key))
        assertTrue(ConfProvisioning.isValidKey("  $key\n"))
        assertFalse(ConfProvisioning.isValidKey(key.dropLast(1)))
        assertFalse(ConfProvisioning.isValidKey("   "))
    }
}
