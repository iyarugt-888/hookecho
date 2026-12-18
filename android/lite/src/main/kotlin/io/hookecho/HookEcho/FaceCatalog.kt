package io.hookecho.HookEcho

/** Only a catalog key can cross the link. No URLs, package names or APKs from peers. */
enum class FaceCatalog(val key: String, val title: String, val detail: String) {
    TABICO("tabico", "Tabico", "Keychain cat · 4 slots"),
    WINDOW("window", "Window", "Window star · 2 slots"),
    LOAF("loaf", "Loaf", "Cozy loaf · 2 slots"),
    MOON("moon", "Moon", "Moonlight · 2 slots"),
    PLAY("play", "Play", "Fish toy · 2 slots"),
    GAZE("gaze", "Gaze", "Golden eyes · 2 slots"),
    SCOPE("face", "Scope", "Radar dial · 6 slots");

    val pkg get() = when (this) {
        TABICO, SCOPE -> "io.hookecho.$key"
        else -> "io.hookecho.tabico.$key"
    }

    companion object {
        const val PATH = "/hookecho/faces/v1/offer"
        fun parse(data: ByteArray) = values().firstOrNull { data.contentEquals(it.key.toByteArray()) }
    }
}
