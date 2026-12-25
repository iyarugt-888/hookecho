package io.hookecho.HookEcho.wear

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.time.Instant
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SnapshotSourceTest {
    @Test fun switchingSourcesOfflineHidesTheOldReadingWithoutDeletingIt() {
        val app = ApplicationProvider.getApplicationContext<Context>()
        val original = WatchSettings(site = "KTLX", locationMode = LocationMode.Off)
        val scan = Snapshot.Meta("KTLX", Product.Reflectivity, Instant.now(), 42f, 35.33, -97.28,
            origin = "Site", generation = java.util.UUID.randomUUID().toString(), level3Code = "N0B")
        val manifest = File(app.filesDir, Snapshot.META)
        manifest.writeText(scan.toJson())
        fun read(settings: WatchSettings): Snapshot.Meta? {
            WatchSettings.save(app, settings)
            return Snapshot.meta(app)
        }
        assertEquals(scan, read(original))
        assertNull(read(original.copy(site = "KINX")))
        assertNull(read(original.copy(product = Product.Velocity)))
        assertNull(read(original.copy(tilt = 1)))
        assertEquals(scan, read(original.copy(product = Product.Hydrometeor, tilt = 2)))
        assertEquals(scan, read(original))
    }
}
