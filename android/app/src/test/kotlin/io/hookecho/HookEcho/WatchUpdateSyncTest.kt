package io.hookecho.HookEcho

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class WatchUpdateSyncTest {
    private val sha = "0123456789abcdef0123456789abcdef01234567"

    @Test
    fun aCiBuildIsAnnouncedWithItsWatchApkAndALocalBuildIsNot() {
        val a = WatchUpdateSync.announcement(812, sha, "0.9.0", 90000, "a".repeat(64), 5)!!
        assertEquals(1, a.getInt("protocol"))
        assertEquals(812, a.getInt("build"))
        assertEquals(sha, a.getString("sha"))
        assertEquals(90000L, a.getLong("code"))
        assertEquals("a".repeat(64), a.getString("wear_sha256"))
        assertNull(WatchUpdateSync.announcement(0, sha, "0.9.0", 90000, "", 5))
        assertNull(WatchUpdateSync.announcement(812, "", "0.9.0", 90000, "", 5))
    }
}
