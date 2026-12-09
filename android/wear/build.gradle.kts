// HookEcho for Wear OS: a standalone watch app. Kotlin + Compose for Wear for the screens, the
// Rust lite raster (crates/hookecho-lite, built by cargo-ndk into src/main/jniLibs — see
// ../build-wear.sh) for decoding and painting the radar.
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

// The site list comes from the one committed registry, copied into the APK at build time.
val sitesAssets = layout.buildDirectory.dir("generated/sites-assets")
val copySites by tasks.registering(Copy::class) {
    from(rootProject.file("../site/src/data/nexrad-sites.json"))
    into(sitesAssets)
}

android {
    namespace = "io.hookecho.HookEcho.wear"
    compileSdk = 35

    defaultConfig {
        // Its own id: the watch app installs and updates on its own, beside the phone app.
        applicationId = "io.hookecho.HookEcho.wear"
        // Wear OS 3 (API 30) and up: Pixel Watch (all), Galaxy Watch 4 and later.
        minSdk = 30
        targetSdk = 35
        versionCode = cargoVersionCode
        versionName = cargoVersion
        ndk {
            // Wear OS ships both: some watches still run a 32-bit userspace.
            abiFilters += listOf("arm64-v8a", "armeabi-v7a")
        }
    }

    buildFeatures { compose = true }
    composeOptions { kotlinCompilerExtensionVersion = "1.5.14" }

    kotlinOptions { jvmTarget = "17" }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets["main"].jniLibs.srcDirs("src/main/jniLibs")
    sourceSets["main"].assets.srcDir(sitesAssets)

    tasks.named("preBuild") {
        dependsOn(copySites)
        doFirst {
            file("src/main/jniLibs").listFiles()?.forEach { abi ->
                abi.listFiles()?.filter { it.name != "libhookecho_lite.so" }?.forEach { it.delete() }
            }
        }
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
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}
