// Watch Face Format packages contain only resources. Weather lives in :wear.
plugins {
    id("com.android.application")
}

android {
    namespace = "io.hookecho.face"
    compileSdk = 35
    sourceSets["main"].res.srcDirs("../motion/sky", "../motion/radar")
    // Strip generated R classes but retain every drawable referenced by name in WFF.
    buildTypes.configureEach {
        isMinifyEnabled = true
        isShrinkResources = false
    }
    defaultConfig {
        applicationId = "io.hookecho.face"
        minSdk = 34
        targetSdk = 35
        versionCode = 2
        versionName = "1.1"
    }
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
