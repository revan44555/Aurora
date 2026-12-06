plugins {
    alias(libs.plugins.android.test)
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
    androidTestImplementation(libs.androidx.test.uiautomator)
}
