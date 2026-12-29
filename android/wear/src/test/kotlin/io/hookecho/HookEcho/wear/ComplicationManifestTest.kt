package io.hookecho.HookEcho.wear

import java.io.File
import javax.xml.parsers.DocumentBuilderFactory
import org.junit.Assert.*
import org.junit.Test
import org.w3c.dom.Element

/** A provider missing any of these never appears in the picker, or is refused by the system. */
class ComplicationManifestTest {
    @Test fun rainAndStormProvidersAreRegistered() {
        val doc = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(File("src/main/AndroidManifest.xml"))
        fun all(e: Element, tag: String) = e.getElementsByTagName(tag).let { n -> List(n.length) { n.item(it) as Element } }
        val strings = File("src/main/res/values/strings.xml").readText()
        for (type in listOf(WarningComplication::class.java, NextRainComplication::class.java, NearestStormComplication::class.java, ModelChangeComplication::class.java) + RuleStore.providers) {
            val s = all(doc.documentElement, "service").single { it.getAttribute("android:name") == "." + type.simpleName }
            assertEquals("true", s.getAttribute("android:exported"))
            assertEquals("com.google.android.wearable.permission.BIND_COMPLICATION_PROVIDER", s.getAttribute("android:permission"))
            assertEquals("android.support.wearable.complications.ACTION_COMPLICATION_UPDATE_REQUEST",
                all(s, "action").single().getAttribute("android:name"))
            assertTrue(File("src/main/res/drawable/${s.getAttribute("android:icon").removePrefix("@drawable/")}.xml").isFile)
            assertTrue(strings.contains("name=\"${s.getAttribute("android:label").removePrefix("@string/")}\""))
            val meta = all(s, "meta-data").associate { it.getAttribute("android:name").substringAfterLast('.') to it.getAttribute("android:value") }
            assertEquals(mapOf("SUPPORTED_TYPES" to "SHORT_TEXT,LONG_TEXT", "UPDATE_PERIOD_SECONDS" to "1800"), meta)
        }
    }
}
