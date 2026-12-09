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
