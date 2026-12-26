// The radar core the watch and the car share: Level 3 fetch from the public Unidata bucket, the
// Rust lite raster (crates/hookecho-lite, built by cargo-ndk into src/main/jniLibs, see
// ../build-wear.sh), Web Mercator maths, the site registry and USGS basemap tiles.
//
// The Kotlin package stays `io.hookecho.HookEcho.wear`: the JNI symbols in
// crates/hookecho-lite/src/android.rs are bound to `io.hookecho.HookEcho.wear.LiteRaster`.
plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

// The site list comes from the one committed registry, copied in at build time.
val sitesAssets = layout.buildDirectory.dir("generated/sites-assets")
val copySites by tasks.registering(Copy::class) {
    from(rootProject.file("../site/src/data/nexrad-sites.json"))
    into(sitesAssets)
}

android {
    namespace = "io.hookecho.HookEcho.lite"
    compileSdk = 35

    defaultConfig {
        minSdk = 29
        consumerProguardFiles("consumer-rules.pro")
    }

    kotlinOptions { jvmTarget = "17" }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets["main"].jniLibs.srcDirs("src/main/jniLibs")
    sourceSets["main"].assets.srcDir(sitesAssets)

    tasks.named("preBuild") {
        dependsOn(copySites)
        // cargo-ndk copies build-script leftovers next to the cdylib; only the raster ships.
        doFirst {
            file("src/main/jniLibs").listFiles()?.forEach { abi ->
                abi.listFiles()?.filter { it.name != "libhookecho_lite.so" }?.forEach { it.delete() }
            }
        }
    }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}

// Both galleries show the actual Watch Face Format picker artwork.
val facePreviews by tasks.registering(Sync::class) {
    for (module in listOf("tabico", "face")) {
        from(rootProject.file("$module/src/main/res/drawable-nodpi/preview.png")) {
            rename { "$module.png" }
        }
    }
    for (story in rootProject.extra["stories"].toString().split(",")) {
        from(rootProject.file("stories/src/$story/res/drawable-nodpi/preview.png")) {
            rename { "$story.png" }
        }
    }
    into(layout.buildDirectory.dir("generated/facePreviews"))
}
android.sourceSets["main"].assets.srcDir(layout.buildDirectory.dir("generated/facePreviews"))
tasks.named("preBuild") { dependsOn(facePreviews) }
