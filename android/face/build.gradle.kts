// Watch Face Format packages contain only resources. Weather lives in :wear.
plugins {
    id("com.android.application")
}

android {
    namespace = "io.hookecho.face"
    compileSdk = 35
    // Strip generated R classes but retain every drawable referenced by name in WFF.
    buildTypes.configureEach {
        isMinifyEnabled = true
        isShrinkResources = false
    }
    defaultConfig {
        applicationId = "io.hookecho.face"
        minSdk = 34
        targetSdk = 35
        versionCode = 1
        versionName = "1.0"
    }
}
