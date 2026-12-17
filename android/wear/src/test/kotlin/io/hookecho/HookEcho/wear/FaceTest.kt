package io.hookecho.HookEcho.wear

import java.time.Instant
import org.junit.Assert.*
import org.junit.Test

class FaceTest {
    @Test fun expiresFromScanTime() {
        val now = Instant.parse("2026-01-01T00:00:00Z")
        assertFalse(validRadarScan(now.plusSeconds(1), now))
        assertTrue(validRadarScan(now.minusSeconds(1799), now))
        assertFalse(validRadarScan(now.minusSeconds(1800), now))
    }
}
