package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.FaceCatalog
import org.junit.Assert.*
import org.junit.Test

class FaceVersionsTest {
    private val face = FaceCatalog.TABICO
    private val metadata = """{"applicationId":"io.hookecho.tabico","elements":[{"versionCode":6,"versionName":"1.4"}]}"""

    @Test fun comparesCodesAndShowsVersions() {
        val bundled = FaceVersion.bundled(face, metadata)
        assertEquals(face.detail, FaceVersions(bundled, null).detail(face))
        val update = FaceVersions(bundled, FaceVersion(5, "1.3"))
        assertTrue(update.update)
        assertEquals("1.3 → 1.4", update.detail(face))
        assertFalse(FaceVersions(bundled, bundled).update)
        assertTrue(FaceVersions(bundled, FaceVersion(7, "1.4")).newerInstalled)
    }

    @Test fun rejectsWrongOrAmbiguousPackage() {
        assertTrue(runCatching { FaceVersion.bundled(FaceCatalog.SCOPE, metadata) }.isFailure)
        assertTrue(runCatching { FaceVersion.bundled(face, metadata.replace("[{", "[{}, {")) }.isFailure)
    }
}
