// Root Gradle build. The single `:app` module packages the Rust `.so` (built by cargo-ndk) into a
// NativeActivity APK. The only JVM source is the background alert service (see
// app/src/main/kotlin) — everything the user sees is drawn by Rust.
plugins {
    id("com.android.application") version "8.5.2" apply false
    id("org.jetbrains.kotlin.android") version "1.9.24" apply false
    // Off-device renders of the watch screens (wear/src/test/.../ScreenshotTest.kt).
    id("app.cash.paparazzi") version "1.3.4" apply false
}

extra["stories"] = "window,loaf,moon,play,gaze"

// Robolectric would fetch its Android runtime jars itself, from inside the first test that needs
// each one: outside Gradle's cache, and a refused download reads as a failed test. Resolve them
// here like any other dependency and run the tests offline. One jar per SDK the tests ask for
// (@Config, robolectric.properties, or targetSdk); a new SDK needs its line from the
// DefaultSdkProvider of the robolectric version in app and wear. An unlisted one fails by name.
val robolectricSdks = listOf("14-robolectric-10818077-i7", "15-robolectric-12650502-i7")
val robolectricJars = tasks.register<Sync>("robolectricJars") {
    // One configuration each: together, Gradle would keep only the newest version.
    robolectricSdks.forEach {
        from(configurations.detachedConfiguration(dependencies.create("org.robolectric:android-all-instrumented:$it")))
    }
    into(layout.buildDirectory.dir("robolectric"))
}
configure(listOf(project(":app"), project(":wear"))) {
    tasks.withType<Test>().configureEach {
        dependsOn(robolectricJars)
        systemProperty("robolectric.offline", "true")
        systemProperty("robolectric.dependency.dir", robolectricJars.get().destinationDir.path)
    }
}
