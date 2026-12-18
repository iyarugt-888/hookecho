package io.hookecho.HookEcho

/** Only a catalog key can cross the link. No URLs, package names or APKs from peers. */
enum class FaceCatalog(val key: String, val title: String, val detail: String) {
    TABICO("tabico", "Tabico", "Keychain cat · 4 slots"),
    SCOPE("face", "Scope", "Radar dial · 6 slots");

    val pkg get() = "io.hookecho.$key"

    companion object {
        const val PATH = "/hookecho/faces/v1/offer"
        fun parse(data: ByteArray) = values().firstOrNull { data.contentEquals(it.key.toByteArray()) }
    }
}
