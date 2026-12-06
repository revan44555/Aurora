plugins {
    // The root build declares the AGP test plugin version; apply it statically here so
    // Kotlin DSL generates the Android Test extension and dependency accessors.
    id("com.android.test")
}

android {
    namespace = "io.github.artcraftandroid.capcraft.macrobenchmark"
    compileSdk = 37

    // Benchmark the app module, with a matching release test variant.
    targetProjectPath = ":app"

    defaultConfig {
        minSdk = 29
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    // AGP's TestBuildType container may not pre-register release. Create it explicitly
    // before variant selection; this avoids the named() lookup performed by release {}.
    buildTypes {
        maybeCreate("release").apply {
            // The tested app is minified; the benchmark APK must also enable R8
            // so AGP's checkTestedAppObfuscationRelease accepts this pairing.
            isMinifyEnabled = true

            // Keep AGP's standard rules for the minified test APK.
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))

            // TestBuildType.testProguardFiles is specifically consumed when processing
            // test code. Putting this file in proguardFiles does not configure that pass.
            testProguardFiles("proguard-rules.pro")
        }
    }
}

androidComponents {
    beforeVariants(selector().all()) { variant ->
        variant.enable = variant.buildType == "release"
    }
}

dependencies {
    // A com.android.test module exposes the test APK's compile/runtime classpath
    // through the standard implementation configuration (not androidTestImplementation).
    implementation(libs.androidx.benchmark.macro)
    implementation(libs.androidx.test.ext.junit)
    implementation(libs.androidx.test.runner)

    // The com.android.test APK is minified independently from the target app.
    // Put all classes referenced by Lifecycle, Macrobenchmark, and AndroidX Test
    // directly on this APK's R8 classpath.
    implementation(libs.androidx.arch.core.runtime)
    implementation(libs.androidx.profileinstaller)
    implementation(libs.androidx.startup.runtime)
    implementation(libs.errorprone.annotations)
}
