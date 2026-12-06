plugins {
    // AGP is already loaded by the root application plugin; avoid requesting a second,
    // versioned copy whose classpath version Gradle cannot identify.
    id(libs.plugins.android.test.get().pluginId)
}

android {
    namespace = "io.github.artcraftandroid.capcraft.macrobenchmark"
    compileSdk = 37

    // Benchmark the actual optimized release variant; the test APK is separate from Aurora.
    targetProjectPath = ":app"
    targetVariant = "release"

    defaultConfig {
        minSdk = 29
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
}

dependencies {
    androidTestImplementation(libs.androidx.benchmark.macro)
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.androidx.test.runner)
}
