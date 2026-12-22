package io.hookecho.HookEcho

import org.junit.Assert.*
import org.junit.Test

class HrrrInventoryTest {
    private val run = 1728000000L

    @Test fun extendedCyclesFirstEvenAcrossMidnight() {
        val runs = HrrrInventory.candidates(run + 5 * 3600 + 55 * 60, false)
        assertEquals(listOf(run, run - 21600), runs.take(2))
        assertEquals(6, runs.distinct().size)
        assertEquals(run + 3600, HrrrInventory.candidates(run + 3700, true).first())
    }

    @Test fun previousCompleteCycleBeatsAnIncompleteExtendedRun() {
        val runs = HrrrInventory.candidates(run, false)
        val full = (0..48).map { it * 60 }
        assertEquals(run - 21600, HrrrInventory.prioritize(runs) {
            if (it == run) full - 120 else full
        }.first())
        assertEquals(run, HrrrInventory.prioritize(runs) { full }.first())
        assertEquals(run, HrrrInventory.prioritize(runs) { full.take(3) }.first())
    }

    @Test fun requiresFileAndIndexForEachHour() {
        val p = HrrrInventory.prefix(run, false)
        val xml = listOf("00", "00.idx", "01", "02.idx", "03.idx", "03", "48", "48.idx")
            .joinToString("") { "<Key>$p${it.take(2)}.grib2${it.drop(2)}</Key>" } + "</ListBucketResult>"
        assertEquals(listOf(0, 180, 2880), HrrrInventory.parse(xml, run, false))
        assertTrue(HrrrInventory.parse(xml, run - 3600, false).isEmpty())
        assertEquals(listOf(135, 150, 165, 180),
            HrrrInventory.parse(xml.replace("wrfsfcf", "wrfsubhf"), run, true))
    }
}
