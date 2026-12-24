package io.hookecho.HookEcho.wear

import java.time.Instant

/**
 * What a rebuilt screen may show for something it had selected. The selection is saved as an id,
 * never as the observation: what comes back is looked up in what is current, or not at all.
 */
internal sealed interface Restored<out T> {
    /** The source has not answered yet: say so, and keep the place. */
    data object Waiting : Restored<Nothing>
    /** It is over, too old or no longer listed: go up to the list it came from. */
    data object Gone : Restored<Nothing>
    data class Found<T>(val item: T) : Restored<T>
}

/** The alert [id], if it is still in force. [answered] once NWS has replied, well or badly. */
internal fun restoreAlert(id: String?, alerts: WatchAlerts, answered: Boolean, now: Instant): Restored<Alert> {
    val live = alerts.active(now).all.firstOrNull { it.id == id }
    return when {
        id == null -> Restored.Gone
        live != null -> Restored.Found(live)
        answered -> Restored.Gone
        else -> Restored.Waiting
    }
}

/** Names a tracked cell: ids are local to a radar and are reused, so the scan is part of it. */
internal data class TrackKey(val site: String, val cell: String, val scan: Long, val archive: Boolean) {
    fun encode() = "$site|$cell|$scan|$archive"

    companion object {
        fun of(t: TrackSnapshot) = TrackKey(t.site.id, t.cell.id, t.scan.epochSecond, t.archive)

        fun decode(s: String?): TrackKey? {
            val p = s?.split('|')?.takeIf { it.size == 4 } ?: return null
            return TrackKey(p[0], p[1], p[2].toLongOrNull() ?: return null, p[3].toBooleanStrictOrNull() ?: return null)
        }
    }
}

/**
 * The cell [key] names, from the radar's table as just fetched. An archive cell has to be the same
 * scan. A live one may come from a later scan, but only within the quarter hour a live cell is
 * shown as current; after that the same id may be another storm.
 */
internal fun restoreTrack(key: TrackKey?, site: Site, storms: StormCells?, failed: Boolean, archive: Boolean, now: Instant): Restored<TrackSnapshot> {
    if (key == null || key.site != site.id || key.archive != archive) return Restored.Gone
    if (storms == null) return if (failed) Restored.Gone else Restored.Waiting
    val scan = storms.time ?: return Restored.Gone
    val cell = storms.cells.firstOrNull { it.id == key.cell } ?: return Restored.Gone
    val current = if (archive) scan.epochSecond == key.scan
        else scan.epochSecond - key.scan in 0..900 && now.epochSecond - scan.epochSecond in 0..900
    return if (current) Restored.Found(TrackSnapshot(site, scan, cell, archive)) else Restored.Gone
}
