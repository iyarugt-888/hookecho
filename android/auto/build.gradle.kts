// HookEcho for Android Auto: a weather-category car app (androidx.car.app) packaged inside the
// phone app, which depends on this library. The car shows the newest NEXRAD Level 3 scan around
// the car on a map surface, the strongest echo nearby, the radar site and product, and the NWS
// alerts for where the car is. It draws with the same Rust raster as the watch (../lite).
plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    id("app.cash.paparazzi")
}

android {
    namespace = "io.hookecho.HookEcho.auto"
    compileSdk = 35

    defaultConfig {
        minSdk = 29
    }

    kotlinOptions { jvmTarget = "17" }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(project(":lite"))
    // 1.7: the weather category and MapWithContentTemplate (car API level 7).
    implementation("androidx.car.app:app:1.7.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}
