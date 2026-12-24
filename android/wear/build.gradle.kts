// HookEcho for Wear OS: a standalone watch app. Kotlin + Compose for Wear for the screens, the
// Rust lite raster (crates/hookecho-lite, through the shared :lite module — see ../lite) for
// decoding and painting the radar.
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("app.cash.paparazzi")
}

val cargoVersion: String =
    Regex("""(?m)^version\s*=\s*"([^"]+)"""")
        .find(rootProject.file("../Cargo.toml").readText())
        ?.groupValues?.get(1)
        ?: error("no version in ../Cargo.toml")
val cargoVersionCode: Int = cargoVersion.split(".", "-")
    .let { it[0].toInt() * 1_000_000 + it[1].toInt() * 10_000 + it[2].toInt() }

// The CI build this is (the workflow run number) and its commit, as the Rust app has them
// (HOOKECHO_BUILD, GITHUB_SHA). A local build has 0 and "": it is never offered a CI update
// unless the watch's settings allow it. See WatchUpdater.kt (watch) and WatchUpdateSync.kt (phone).
val hookechoBuild: Int = System.getenv("HOOKECHO_BUILD")?.trim()?.toIntOrNull()?.coerceAtLeast(0) ?: 0
val hookechoSha: String = System.getenv("GITHUB_SHA")?.trim()?.lowercase()
    ?.takeIf { Regex("[0-9a-f]{40}").matches(it) } ?: ""

android {
    namespace = "io.hookecho.HookEcho.wear"
    compileSdk = 35

    defaultConfig {
        // Its own id: the watch app installs and updates on its own, beside the phone app.
        // The phone app's id: the Wearable Data Layer only links a phone app and a watch app
        // with the same package name and signing key (the companion relay, RelayListener).
        applicationId = "io.hookecho.HookEcho"
        // Wear OS 3 (API 30) and up: Pixel Watch (all), Galaxy Watch 4 and later.
        minSdk = 30
        targetSdk = 35
        versionCode = cargoVersionCode
        versionName = cargoVersion
        buildConfigField("int", "HOOKECHO_BUILD", "$hookechoBuild")
        buildConfigField("String", "HOOKECHO_SHA", "\"$hookechoSha\"")
        // The same, readable from an APK file before it is installed (WatchUpdater checks a
        // download is the watch build it asked for, not the phone's or another run's).
        manifestPlaceholders["hookechoBuild"] = "$hookechoBuild"
        manifestPlaceholders["hookechoSha"] = hookechoSha
        ndk {
            // Wear OS ships both: some watches still run a 32-bit userspace.
            abiFilters += listOf("arm64-v8a", "armeabi-v7a")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }
    // The activity tests read the real theme and strings.
    testOptions { unitTests.isIncludeAndroidResources = true }
    composeOptions { kotlinCompilerExtensionVersion = "1.5.14" }

    kotlinOptions { jvmTarget = "17" }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildTypes {
        // Shrunk: a watch installs over Bluetooth and keeps little storage. The default optimize
        // rules keep native method names, which the JNI symbols in hookecho-lite depend on.
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
        }
    }

    // Same stable-signing arrangement as the phone app (see app/build.gradle.kts).
    val ksFile = System.getenv("HOOKECHO_KEYSTORE").takeUnless { it.isNullOrEmpty() }
    val ksPass = System.getenv("HOOKECHO_KEYSTORE_PASS").takeUnless { it.isNullOrEmpty() }
    if (ksFile != null && ksPass != null) {
        signingConfigs {
            create("stable") {
                storeFile = file(ksFile)
                storePassword = ksPass
                keyAlias = "hookecho"
                keyPassword = ksPass
                storeType = "PKCS12"
            }
        }
        buildTypes.getByName("debug").signingConfig = signingConfigs.getByName("stable")
        buildTypes.getByName("release").signingConfig = signingConfigs.getByName("stable")
    } else {
        buildTypes.getByName("release").signingConfig = signingConfigs.getByName("debug")
    }
}

dependencies {
    // The shared radar core: Level 3 fetch, the Rust raster, map maths, sites, basemap.
    implementation(project(":lite"))
    val composeBom = platform("androidx.compose:compose-bom:2024.06.00")
    implementation(composeBom)
    implementation("androidx.activity:activity-compose:1.9.0")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.wear.compose:compose-material:1.3.1")
    implementation("androidx.wear.compose:compose-foundation:1.3.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1")
    // Tiles and complications: the watch's widgets.
    implementation("androidx.wear.tiles:tiles:1.4.0")
    implementation("androidx.wear.protolayout:protolayout:1.2.0")
    implementation("androidx.wear.watchface:watchface-complications-data-source-ktx:1.2.1")
    implementation("androidx.concurrent:concurrent-futures:1.2.0")
    implementation("androidx.work:work-runtime-ktx:2.9.1")
    // The watch companion link (phone → watch detections), over the Wearable Data Layer.
    implementation("com.google.android.gms:play-services-wearable:18.2.0")
    // play-services-wearable brings an old Fragment; activity-result permission requests need 1.3+.
    implementation("androidx.fragment:fragment-ktx:1.8.2")
    // First, so its matchers win over an older copy another test library carries.
    testImplementation("org.hamcrest:hamcrest:2.2")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
    // The activity itself, off a device: only this shows what survives being rebuilt.
    testImplementation("org.robolectric:robolectric:4.14.1")
    testImplementation(composeBom)
    testImplementation("androidx.compose.ui:ui-test-junit4")
}

// Package the signed, resource-only WFF apps with the matching watch variant.
// A local install never needs a server, a phone or an APK supplied by a message.
listOf("debug", "release").forEach { name ->
    val stories = rootProject.extra["stories"].toString().split(",")
    val faces = tasks.register<Sync>("bundleFaces" + name.replaceFirstChar { it.uppercase() }) {
        for (module in listOf("tabico", "face")) {
            dependsOn(":" + module + ":assemble" + name.replaceFirstChar { it.uppercase() })
            from(rootProject.file("$module/build/outputs/apk/$name/output-metadata.json")) {
                rename { "$module.json" }
            }
            from(rootProject.file("$module/build/outputs/apk/$name/$module-$name.apk")) {
                rename { "$module.apk" }
            }
        }
        dependsOn(":stories:assemble" + name.replaceFirstChar { it.uppercase() })
        for (story in stories) {
            from(rootProject.file("stories/build/outputs/apk/$story/$name/output-metadata.json")) {
                rename { "$story.json" }
            }
            from(rootProject.file("stories/build/outputs/apk/$story/$name/stories-$story-$name.apk")) {
                rename { "$story.apk" }
            }
        }
        into(layout.buildDirectory.dir("generated/faceAssets/$name/faces"))
        doLast {
            check((listOf("tabico", "face") + stories).all { destinationDir.resolve("$it.apk").isFile && destinationDir.resolve("$it.json").isFile })
        }
    }
    android.sourceSets.getByName(name).assets.srcDir(layout.buildDirectory.dir("generated/faceAssets/$name"))
    tasks.matching { it.name == "pre" + name.replaceFirstChar { it.uppercase() } + "Build" }.configureEach { dependsOn(faces) }
}
