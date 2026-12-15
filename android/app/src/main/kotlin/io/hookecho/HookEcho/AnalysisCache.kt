package io.hookecho.HookEcho

import java.io.File
import java.security.MessageDigest
import org.json.JSONObject

/** Called under PointWorker's single native permit. Preserve the original generation timestamp. */
internal class AnalysisCache(root: File, request: JSONObject) {
    private val directory = File(root, "watch-analysis-v1")
    private val pinned = request.optLong("run") > 0 && request.optString("service") == "map-frame"
    private val file: File

    init {
        // Flat request. A retry, including after process recreation, has a different attempt token.
        val canonical =
            request
                .keys()
                .asSequence()
                .filterNot { it == "token" || it == "unmetered" }
                .sorted()
                .joinToString {
                    JSONObject.quote(it) + "=" + JSONObject.quote(request.get(it).toString())
                }
        val key =
            MessageDigest.getInstance("SHA-256").digest(canonical.toByteArray()).joinToString("") {
                "%02x".format(it)
            }
        file = File(directory, key)
    }

    fun read(now: Long): JSONObject? =
        runCatching {
                require(file.length() in 1..PointLink.MAX_FRAME.toLong())
                val body = JSONObject(file.readText())
                require(body.getBoolean("done") && body.getInt("v") == 1)
                require(now - body.getLong("now") in 0L..(if (pinned) 21600L else 45L))
                body
            }
            .getOrNull()

    fun save(body: JSONObject) {
        if (!body.optBoolean("done")) return
        runCatching {
            directory.mkdirs()
            val temp = File.createTempFile("reply", ".tmp", directory)
            temp.writeText(body.toString())
            temp.renameTo(file)
            directory
                .listFiles()
                ?.sortedByDescending { it.lastModified() }
                ?.drop(32)
                ?.forEach { it.delete() }
        }
    }
}
