pluginManagement {
    // The marker POM is an extra point of failure on clean runners. Use its
    // implementation artifact directly, with the same version as the root build.
    resolutionStrategy {
        eachPlugin {
            if (requested.id.id == "app.cash.paparazzi" && requested.version != null) {
                useModule("app.cash.paparazzi:paparazzi-gradle-plugin:${requested.version}")
            }
        }
    }
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "HookEcho"
include(":app")
// The Wear OS app (Pixel Watch and other Wear OS 3+ watches); see wear/build.gradle.kts.
include(":wear")
// The radar core the watch and the car share (Level 3 fetch, Rust raster, map maths, sites).
include(":lite")
// Android Auto: the car screen, packaged inside the phone app (see auto/build.gradle.kts).
include(":auto")
include(":face")
include(":tabico")
include(":stories")
