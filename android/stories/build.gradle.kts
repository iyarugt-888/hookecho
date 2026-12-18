// Watch Face Format packages contain only resources. Weather lives in :wear.
plugins {
    id("com.android.application")
}

android {
    namespace = "io.hookecho.stories"
    flavorDimensions += "story"
    rootProject.extra["stories"].toString().split(",").forEach { story ->
        productFlavors.create(story) {
            dimension = "story"
            applicationIdSuffix = ".$story"
        }
    }
    compileSdk = 35
    sourceSets["main"].res.srcDirs("../motion/sky", "../motion/cats")
    // Strip generated R classes but retain every drawable referenced by name in WFF.
    buildTypes.configureEach {
        isMinifyEnabled = true
        isShrinkResources = false
    }
    defaultConfig {
        applicationId = "io.hookecho.tabico"
        minSdk = 34
        targetSdk = 35
        versionCode = 3
        versionName = "1.2"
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
