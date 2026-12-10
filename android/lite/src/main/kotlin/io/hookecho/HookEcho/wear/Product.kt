package io.hookecho.HookEcho.wear

/**
 * The Level 3 products the watch and the car show, all at the 0.5° tilt. [index] is the
 * product number `crates/hookecho-lite` takes over JNI (`nativeSetProduct`); [code] is the
 * product in the bucket's keys.
 */
enum class Product(val index: Int, val code: String, val short: String, val label: String) {
    Reflectivity(0, "N0B", "REF", "Reflectivity"),
    Velocity(1, "N0G", "VEL", "Velocity"),
    Correlation(2, "N0C", "CC", "Correlation coefficient"),
    ;

    /** The product after this one, for a chip or a car button that steps through them. */
    fun next(): Product = values()[(ordinal + 1) % values().size]

    companion object {
        /**
         * A saved product by [name], or the old on/off velocity switch when none was saved
         * (settings from before the product choice had only that).
         */
        fun saved(name: String?, legacyVelocity: Boolean): Product =
            name?.let { n -> values().firstOrNull { it.name == n } }
                ?: if (legacyVelocity) Velocity else Reflectivity
    }
}
