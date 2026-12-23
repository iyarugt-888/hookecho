package io.hookecho.HookEcho

import java.time.ZoneId
import org.junit.Assert.*
import org.junit.Test

class WatchCardsTest {
    @Test fun timesAreLocalAndTwelveHour() {
        assertEquals("Oct 4 2026 4:30 pm", watchTime(1791149400L, ZoneId.of("America/Chicago")))
    }

    @Test fun theScheduleSaysWhatIsSet() {
        assertTrue(forecastSchedule(ForecastWorker.Config()).startsWith("Off."))
        assertEquals("Every 4 hours, for this phone's last position", forecastSchedule(ForecastWorker.Config(hours = 4)))
        assertEquals("Every hour, for the watch's place", forecastSchedule(ForecastWorker.Config(hours = 1, watchLat = 35.0, watchLon = -97.0)))
    }
}
