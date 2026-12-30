import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

// Optional release keystore: loaded from android/keystore.properties (ignored by git) or
// environment variables (LANTERN_KEYSTORE_FILE, LANTERN_KEYSTORE_PASSWORD,
// LANTERN_KEY_ALIAS, LANTERN_KEY_PASSWORD). Without it a release is not built, unless the local
// debug key is asked for with -PallowDebugSigning (private sideload builds): an APK signed with
// that key can only be updated by the machine that built it.
val keystoreProps = Properties().apply {
    val file = rootProject.file("keystore.properties")
    if (file.isFile) file.inputStream().use(::load)
}
fun signingValue(prop: String, env: String): String? =
    keystoreProps.getProperty(prop)?.takeIf { it.isNotBlank() }
        ?: System.getenv(env)?.takeIf { it.isNotBlank() }

val releaseKeystoreFile = signingValue("storeFile", "LANTERN_KEYSTORE_FILE")?.let { file(it) }
val hasReleaseSigning = releaseKeystoreFile?.isFile == true &&
    signingValue("storePassword", "LANTERN_KEYSTORE_PASSWORD") != null &&
    signingValue("keyAlias", "LANTERN_KEY_ALIAS") != null &&
    signingValue("keyPassword", "LANTERN_KEY_PASSWORD") != null
val allowDebugSigning = providers.gradleProperty("allowDebugSigning").orNull.let { it != null && it != "false" }

// (only when a release is packaged: the unit tests and the debug build need no keystore)
if (!hasReleaseSigning && !allowDebugSigning) {
    gradle.taskGraph.whenReady {
        if (listOf("packageRelease", "signReleaseBundle").any { hasTask("${project.path}:$it") }) {
            throw GradleException(
                "No usable release keystore: configure android/keystore.properties or the LANTERN_KEYSTORE_FILE, " +
                    "LANTERN_KEYSTORE_PASSWORD, LANTERN_KEY_ALIAS and LANTERN_KEY_PASSWORD variables, " +
                    "or pass -PallowDebugSigning to sign with the local debug key.",
            )
        }
    }
}

// (the ffmpeg libraries below are built for this version: see scripts/build-android-ffmpeg.sh)
val libmpvVersion = "1.1.0"

// libavformat and libavfilter rebuilt by scripts/build-android-ffmpeg.sh: Dolby / DTS
// passthrough and the audio filters. Optional, and all or nothing: every architecture the
// APK is meant for must have both, otherwise the app would count on something its libmpv
// lacks (mpv then waits forever for the sound). Those built for another libmpv are left out:
// their ffmpeg is not the same, and the app would crash.
val customFfmpeg = rootProject.file("../target/android-ffmpeg/jniLibs")
val customFfmpegStamp = rootProject.file("../target/android-ffmpeg/libmpv-version")
val hasCustomFfmpeg = customFfmpegStamp.isFile && customFfmpegStamp.readText().trim() == libmpvVersion &&
    (listOf("arm64-v8a", "armeabi-v7a") + if (project.hasProperty("emulator")) listOf("x86_64") else emptyList())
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
        versionCode = 10
        versionName = "0.6.1"
        buildConfigField("boolean", "HAS_CUSTOM_FFMPEG", "$hasCustomFfmpeg")
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = releaseKeystoreFile
                storePassword = signingValue("storePassword", "LANTERN_KEYSTORE_PASSWORD")
                keyAlias = signingValue("keyAlias", "LANTERN_KEY_ALIAS")
                keyPassword = signingValue("keyPassword", "LANTERN_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
        }
        release {
            // Uses the release keystore when configured (keystore.properties or env vars),
            // or the local debug key if -PallowDebugSigning asks for it (checked above).
            signingConfig = if (hasReleaseSigning) {
                signingConfigs.getByName("release")
            } else {
                signingConfigs.getByName("debug")
            }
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
    implementation("dev.jdtech.mpv:libmpv:$libmpvVersion")
    // installs the baseline profile (src/main/baseline-prof.txt) on a sideloaded app
    implementation("androidx.profileinstaller:profileinstaller:1.4.1")

    testImplementation("junit:junit:4.13.2")
    // a pretend Jellyfin server
    testImplementation("com.squareup.okhttp3:mockwebserver3:5.5.1")
}
