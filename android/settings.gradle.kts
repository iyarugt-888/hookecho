pluginManagement {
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
