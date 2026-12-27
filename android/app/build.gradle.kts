plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

// libavformat and libavfilter rebuilt by scripts/build-android-ffmpeg.sh: Dolby / DTS
// passthrough and the audio filters. Optional, and all or nothing: every architecture the
// APK is meant for must have both, otherwise the app would count on something its libmpv
// lacks (mpv then waits forever for the sound).
val customFfmpeg = rootProject.file("../target/android-ffmpeg/jniLibs")
val hasCustomFfmpeg = (listOf("arm64-v8a", "armeabi-v7a") + if (project.hasProperty("emulator")) listOf("x86_64") else emptyList())
    .all { abi -> listOf("libavformat.so", "libavfilter.so").all { customFfmpeg.resolve("$abi/$it").isFile } }

android {
    namespace = "app.lantern.tv"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }

    defaultConfig {
        applicationId = "app.lantern.tv"
        minSdk = 26
        targetSdk = 36
        versionCode = 2
        versionName = "0.2.0"
        buildConfigField("boolean", "HAS_CUSTOM_FFMPEG", "$hasCustomFfmpeg")
    }

    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
        }
        release {
            // sideloaded app: signed with the debug key, no store upload
            signingConfig = signingConfigs.getByName("debug")
            // R8: without it the interface code runs unoptimised, and stutters on a TV box
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
            ndk {
                // Android TV devices are ARM (the Chromecast runs 32-bit apps)
                // (-Pemulator: adds the emulator's architecture, to test this build on a PC)
                abiFilters += listOf("arm64-v8a", "armeabi-v7a") +
                    if (project.hasProperty("emulator")) listOf("x86_64") else emptyList()
            }
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    testOptions {
        // (unit tests run on the PC, without Android: its classes answer 0 or null there)
        unitTests.isReturnDefaultValues = true
    }

    sourceSets {
        getByName("main") {
            // the interface font (Figtree), shared with the desktop app
            assets.srcDir("../../assets/fonts")
            if (hasCustomFfmpeg) jniLibs.srcDir(customFfmpeg)
        }
    }

    if (hasCustomFfmpeg) {
        packaging {
            // also in the libmpv dependency: the app's own copy comes first
            jniLibs.pickFirsts += listOf("**/libavformat.so", "**/libavfilter.so")
        }
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("io.coil-kt.coil3:coil-compose:3.6.3")
    implementation("io.coil-kt.coil3:coil-network-okhttp:3.6.3")
    implementation("com.squareup.okhttp3:okhttp:5.5.1")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
    implementation("dev.jdtech.mpv:libmpv:1.0.0")
    // installs the baseline profile (src/main/baseline-prof.txt) on a sideloaded app
    implementation("androidx.profileinstaller:profileinstaller:1.4.1")

    testImplementation("junit:junit:4.13.2")
    // a pretend Jellyfin server
    testImplementation("com.squareup.okhttp3:mockwebserver3:5.5.1")
}
