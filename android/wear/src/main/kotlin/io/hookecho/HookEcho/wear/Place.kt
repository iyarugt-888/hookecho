package io.hookecho.HookEcho.wear

import android.content.Context

/** Where "near me" is: the watch's position when allowed and known, else the site. */
fun homePoint(context: Context, settings: WatchSettings, site: Site): DoubleArray =
    (if (settings.useLocation) lastPosition(context) else null) ?: doubleArrayOf(site.lat, site.lon)

/** The site to show: the chosen one, else the nearest to the watch, else KTLX. */
fun pickSite(context: Context, settings: WatchSettings, sites: List<Site>): Site {
    sites.firstOrNull { it.id == settings.site }?.let { return it }
    val here = if (settings.useLocation) lastPosition(context) else null
    if (here != null) Sites.nearest(sites, here[0], here[1], 1).firstOrNull()?.let { return it }
    return sites.firstOrNull { it.id == "KTLX" } ?: sites.first()
}
