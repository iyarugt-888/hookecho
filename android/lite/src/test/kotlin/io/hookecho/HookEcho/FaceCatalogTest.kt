package io.hookecho.HookEcho

import org.junit.Assert.*
import org.junit.Test

class FaceCatalogTest {
    @Test fun onlyExactBundledKeysAreAccepted() {
        for (face in FaceCatalog.values()) assertSame(face, FaceCatalog.parse(face.key.toByteArray()))
        for (key in listOf("", "Tabico", "tabico.apk", "../face", "face ", "https://example.org/face"))
            assertNull(FaceCatalog.parse(key.toByteArray()))
        assertNull(FaceCatalog.parse(ByteArray(100000)))
        assertNull(FaceCatalog.parse(byteArrayOf(-1)))
    }
}
