package io.hookecho.HookEcho.wear

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.wear.compose.material.Chip
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text

/** What a product answers, in a few words: the picker's second line. */
fun productBlurb(p: Product): String = when (p) {
    Product.Reflectivity -> "Where it rains, how hard"
    Product.Velocity -> "Wind toward and away from the radar"
    Product.Correlation -> "Debris, hail and melting layers"
    Product.Hydrometeor -> "Rain, snow, hail, by class"
    Product.EchoTops -> "How high the storms reach"
    Product.Vil -> "Water held aloft: hail cores"
    Product.RainHour -> "Rain fallen in the last hour"
    Product.RainTotal -> "Rain fallen this storm"
}

/** The picker's sections, in order: one scan's fields, storm structure, rainfall. */
val PRODUCT_GROUPS: List<Pair<String, List<Product>>> = listOf(
    "Scan" to listOf(Product.Reflectivity, Product.Velocity, Product.Correlation, Product.Hydrometeor),
    "Storm structure" to listOf(Product.EchoTops, Product.Vil),
    "Rainfall" to listOf(Product.RainHour, Product.RainTotal),
)

/** The row index (headers included) the picker opens centred on: the current product. */
fun productRowIndex(current: Product): Int {
    var i = 0
    for ((_, ps) in PRODUCT_GROUPS) {
        i++ // the group's header
        val at = ps.indexOf(current)
        if (at >= 0) return i + at
        i += ps.size
    }
    return 1
}

/** The radar products, grouped, the current one highlighted; the crown scrolls them. */
@Composable
fun ProductsScreen(current: Product, onPick: (Product) -> Unit, onDismiss: () -> Unit, pin: Pair<String, () -> Unit>? = null) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val rows = mutableListOf<Row>()
        for ((title, ps) in PRODUCT_GROUPS) {
            rows += { ListHeader { Text(title) } }
            for (p in ps) {
                rows += {
                    CrownChip(
                        onClick = { onPick(p) },
                        label = { Text("${p.label} · ${p.short}") },
                        secondaryLabel = { Text(productBlurb(p), maxLines = 2) },
                        colors = if (p == current) actionColors() else rowColors(),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
        pin?.let { (what, add) -> rows += { ValueChip("Pin to dashboard", what, add) } }
        WatchList(rows, centre = productRowIndex(current))
    }
}
