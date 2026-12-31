package io.hookecho.HookEcho.wear

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NwsAlertsTest {
    private fun entry(event: String, id: String, vtec: String? = null) =
        """{"properties":{"id":"$id","event":"$event","status":"Actual"${vtec?.let { ""","parameters":{"VTEC":["$it"]}""" } ?: ""}}}"""

    private fun ids(vararg entries: String) =
        NwsAlerts.parseResponse("""{"features":[${entries.joinToString(",")}]}""")?.map { it.id }

    /** An entry that cannot be read may be a warning, so without one "none" is not known. */
    @Test
    fun anUnreadableEntryIsNeverAnAllClear() {
        val ended = entry("Tornado Warning", "e", "/O.CAN.KOUN.TO.W.0012.240427T0100Z-240427T0145Z/")
        for (bad in listOf("{}", "null", """{"properties":{"event":null}}""", """{"properties":{"event":""}}""")) {
            assertNull(bad, ids(bad))
            assertNull(bad, ids(entry("Tornado Watch", "w"), bad))
            assertNull(bad, ids(bad, ended))
            assertEquals(bad, listOf("a", "w"), ids(bad, entry("Tornado Watch", "w"), entry("Tornado Warning", "a")))
        }
        assertEquals(listOf("w"), ids(entry("Tornado Watch", "w")))
        assertEquals(emptyList<String>(), ids())
    }
}
