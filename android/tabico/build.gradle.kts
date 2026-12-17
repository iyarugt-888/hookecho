// Watch Face Format packages contain only resources. Weather lives in :wear.
plugins {
    id("com.android.application")
}

android {
    namespace = "io.hookecho.tabico"
    compileSdk = 35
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
        versionName = "1.1.1"
    }
}
