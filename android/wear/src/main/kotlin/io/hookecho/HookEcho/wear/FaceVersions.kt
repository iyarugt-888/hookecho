package io.hookecho.HookEcho.wear

import android.content.Context
import android.content.pm.PackageManager
import io.hookecho.HookEcho.FaceCatalog
import org.json.JSONObject

/** Compare Android package codes. Display names can be non-numeric or identical. */
internal data class FaceVersion(val code: Long, val label: String) {
    companion object {
        fun bundled(face: FaceCatalog, metadata: String): FaceVersion {
            val apk = JSONObject(metadata)
            require(apk.getString("applicationId") == face.pkg)
            val variants = apk.getJSONArray("elements")
            require(variants.length() == 1)
            val single = variants.getJSONObject(0)
            return FaceVersion(single.getLong("versionCode"), single.getString("versionName"))
        }
    }
}

internal data class FaceVersions(val bundled: FaceVersion, val installed: FaceVersion?) {
    val newerInstalled get() = installed != null && installed.code > bundled.code
    val update get() = installed != null && installed.code < bundled.code

    fun detail(face: FaceCatalog) = when {
        installed == null -> face.detail
        newerInstalled -> installed.label + " · Newer installed"
        update -> installed.label + " → " + bundled.label
        else -> installed.label + " · Up to date"
    }
}

internal fun Context.faceVersions(face: FaceCatalog): FaceVersions {
    val metadata = assets.open("faces/" + face.key + ".json").bufferedReader().use { it.readText() }
    val installed = try {
        val info = packageManager.getPackageInfo(face.pkg, 0)
        FaceVersion(info.longVersionCode, info.versionName ?: info.longVersionCode.toString())
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }
    return FaceVersions(FaceVersion.bundled(face, metadata), installed)
}
