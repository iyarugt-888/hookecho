package io.hookecho.HookEcho.auto

import androidx.car.app.model.Action
import androidx.car.app.model.ActionStrip
import androidx.car.app.model.CarColor
import androidx.car.app.model.CarIcon
import androidx.car.app.model.ItemList
import androidx.car.app.model.ListTemplate
import androidx.car.app.model.Pane
import androidx.car.app.model.PaneTemplate
import androidx.car.app.model.Row
import androidx.car.app.model.Template
import androidx.car.app.navigation.model.MapController
import androidx.car.app.navigation.model.MapWithContentTemplate
import io.hookecho.HookEcho.wear.Site
import java.time.Instant

/** The car's icons, made once from the module's drawables. */
data class CarIcons(
    val zoomIn: CarIcon,
    val zoomOut: CarIcon,
    val recentre: CarIcon,
    val refresh: CarIcon,
    val sites: CarIcon,
)

/** What the buttons do; the session supplies these. */
interface CarActions {
    fun zoomIn()
    fun zoomOut()
    fun recentre()
    fun refresh()
    fun toggleProduct()
    fun openAlerts()
    fun openSites()
    fun askLocation()
}

/**
 * The car's templates, built from a [CarModel] alone so a test can check them without a car.
 * Pane rows are capped by the host (four while driving); the radar pane uses at most three (a
 * storm row needs a position, so it never comes with the location-off row).
 */
object CarTemplates {
    /** The readings pane: strongest echo nearby, site and age, and alerts. */
    fun pane(model: CarModel, now: Instant, actions: CarActions): PaneTemplate {
        val pane = Pane.Builder()
        if (model.loading && model.scan == null) {
            pane.setLoading(true)
        } else {
            pane.addRow(Row.Builder().setTitle(model.nearText()).addText(model.statusText(now)).build())
            pane.addRow(
                Row.Builder().setTitle(model.alertsText())
                    .apply { model.alerts?.firstOrNull()?.let { addText(it.area.take(120)) } }
                    .build(),
            )
            model.stormText()?.let { pane.addRow(Row.Builder().setTitle(it).build()) }
            if (model.position == null) {
                pane.addRow(Row.Builder().setTitle("Location is off").addText("Showing the radar site, not the car").build())
            }
            pane.addAction(
                Action.Builder().setTitle("Alerts")
                    .apply { if (model.alerts.orEmpty().any { CarAlerts.severityRank(it.severity) <= 1 }) setBackgroundColor(CarColor.RED) }
                    .setOnClickListener { actions.openAlerts() }.build(),
            )
            pane.addAction(
                Action.Builder().setTitle(model.product.next().label.substringBefore(" "))
                    .setOnClickListener { actions.toggleProduct() }.build(),
            )
        }
        return PaneTemplate.Builder(pane.build())
            .setTitle("HookEcho radar")
            .setHeaderAction(Action.APP_ICON)
            .build()
    }

    /** The map buttons: zoom, recentre and pan (the host's own pan button). */
    fun mapStrip(icons: CarIcons, actions: CarActions): ActionStrip = ActionStrip.Builder()
        .addAction(Action.PAN)
        .addAction(Action.Builder().setIcon(icons.zoomIn).setOnClickListener { actions.zoomIn() }.build())
        .addAction(Action.Builder().setIcon(icons.zoomOut).setOnClickListener { actions.zoomOut() }.build())
        .addAction(Action.Builder().setIcon(icons.recentre).setOnClickListener { actions.recentre() }.build())
        .build()

    /**
     * The top strip: refresh and the site picker. Hosts allow two actions, one with a title; while
     * location is off, "Location" takes the titled slot, the picker shows as an icon and refresh
     * is left to the two-minute timer.
     */
    fun topStrip(model: CarModel, icons: CarIcons, actions: CarActions): ActionStrip {
        val b = ActionStrip.Builder()
        if (model.position != null) {
            b.addAction(Action.Builder().setIcon(icons.refresh).setOnClickListener { actions.refresh() }.build())
        }
        if (model.position == null) {
            b.addAction(Action.Builder().setIcon(icons.sites).setOnClickListener { actions.openSites() }.build())
            b.addAction(Action.Builder().setTitle("Location").setOnClickListener { actions.askLocation() }.build())
        } else {
            b.addAction(Action.Builder().setTitle(model.site?.id ?: "Site").setOnClickListener { actions.openSites() }.build())
        }
        return b.build()
    }

    /** The radar screen: the map surface with the pane (car API 7+), or the pane alone. */
    fun radar(model: CarModel, now: Instant, icons: CarIcons, actions: CarActions, mapAllowed: Boolean): Template {
        val pane = pane(model, now, actions)
        if (!mapAllowed) {
            return PaneTemplate.Builder(pane.pane)
                .setTitle("HookEcho radar")
                .setHeaderAction(Action.APP_ICON)
                .setActionStrip(topStrip(model, icons, actions))
                .build()
        }
        return MapWithContentTemplate.Builder()
            .setContentTemplate(pane)
            .setActionStrip(topStrip(model, icons, actions))
            .setMapController(MapController.Builder().setMapActionStrip(mapStrip(icons, actions)).build())
            .build()
    }

    /** Alerts for the car's position, most severe first. */
    fun alerts(alerts: List<CarAlert>?, now: Instant, open: (CarAlert) -> Unit): ListTemplate {
        val b = ListTemplate.Builder().setTitle("Alerts here").setHeaderAction(Action.BACK)
        if (alerts == null) return b.setLoading(true).build()
        val list = ItemList.Builder().setNoItemsMessage("No active NWS alerts for this position")
        for (a in alerts.take(MAX_LIST)) {
            list.addItem(
                Row.Builder().setTitle(a.event)
                    .addText("${a.severity} · ${CarAlerts.remaining(a.expires, now)}")
                    .addText(a.area.take(120))
                    .setOnClickListener { open(a) }
                    .build(),
            )
        }
        return b.setSingleList(list.build()).build()
    }

    /** One alert: what, where, how long, and what to do (the host trims long text while driving). */
    fun alert(a: CarAlert, now: Instant): PaneTemplate {
        val pane = Pane.Builder()
            .addRow(Row.Builder().setTitle(a.headline.ifBlank { a.event }).addText("${a.severity} · ${a.urgency}").build())
            .addRow(Row.Builder().setTitle(CarAlerts.remaining(a.expires, now)).addText(a.area.take(200)).build())
        if (a.instruction.isNotBlank()) {
            pane.addRow(Row.Builder().setTitle("What to do").addText(oneLine(a.instruction).take(300)).build())
        }
        if (a.description.isNotBlank()) {
            pane.addRow(Row.Builder().setTitle("Details").addText(oneLine(a.description).take(300)).build())
        }
        return PaneTemplate.Builder(pane.build()).setTitle(a.event).setHeaderAction(Action.BACK).build()
    }

    /** "Nearest" plus the closest sites; the chosen one is marked. */
    fun sites(nearest: List<Site>, chosen: String?, pick: (String?) -> Unit): ListTemplate {
        val list = ItemList.Builder()
        list.addItem(
            Row.Builder().setTitle(if (chosen == null) "✓ Nearest radar" else "Nearest radar")
                .addText("Follows the car").setOnClickListener { pick(null) }.build(),
        )
        for (s in nearest.take(MAX_LIST - 1)) {
            list.addItem(
                Row.Builder().setTitle((if (s.id == chosen) "✓ " else "") + "${s.id} ${s.city}, ${s.state}")
                    .setOnClickListener { pick(s.id) }.build(),
            )
        }
        return ListTemplate.Builder().setTitle("Radar site").setHeaderAction(Action.BACK)
            .setSingleList(list.build()).build()
    }

    private fun oneLine(s: String) = s.replace(Regex("\\s+"), " ").trim()

    /** Hosts allow at least six list rows while driving. */
    const val MAX_LIST = 6
}
