plugins {
    id("com.android.application")
}

val ndkVersionUsed = "30.0.16248370"

android {
    namespace = "com.daniel.todont"
    compileSdk = 37
    ndkVersion = ndkVersionUsed

    defaultConfig {
        applicationId = "com.daniel.todont"
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "0.2.1"
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // A personal build: signed with the debug key, like Note to Self.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        // Store the native library compressed (about half the size) and
        // extract it at install, instead of mapping it from the APK.
        jniLibs.useLegacyPackaging = true
    }

    sourceSets {
        getByName("debug").jniLibs.directories.add("build/rust/debug")
        getByName("release").jniLibs.directories.add("build/rust/release")
    }
}

// ---- the Rust library (todont-core through android/jni) -----------------

val repoRoot = rootDir.parentFile
val cargo = "${System.getProperty("user.home")}/.cargo/bin/cargo"

/**
 * SQLite features todont never uses, left out to shrink the library by
 * about a sixth. See docs/android.md.
 */
val sqliteFlags = listOf(
    "-USQLITE_ENABLE_FTS3", "-USQLITE_ENABLE_FTS3_PARENTHESIS", "-USQLITE_ENABLE_FTS5",
    "-USQLITE_ENABLE_RTREE", "-USQLITE_ENABLE_DBSTAT_VTAB", "-USQLITE_ENABLE_STAT4",
    "-USQLITE_ENABLE_COLUMN_METADATA", "-USQLITE_ENABLE_LOAD_EXTENSION",
    "-DSQLITE_OMIT_LOAD_EXTENSION", "-USQLITE_SOUNDEX", "-DSQLITE_OMIT_DEPRECATED",
    "-DSQLITE_OMIT_SHARED_CACHE", "-DSQLITE_OMIT_PROGRESS_CALLBACK",
    "-DSQLITE_OMIT_AUTHORIZATION", "-DSQLITE_DQS=0",
).joinToString(" ")

fun cargoTask(name: String, out: String, abis: List<String>) = tasks.register<Exec>(name) {
    group = "build"
    description = "Builds libtodont.so for ${abis.joinToString()}"
    workingDir = repoRoot
    val ndk = androidComponents.sdkComponents.ndkDirectory
    doFirst { environment("ANDROID_NDK_HOME", ndk.get().asFile.path) }
    environment("LIBSQLITE3_FLAGS", sqliteFlags)
    val args = mutableListOf(cargo, "ndk")
    abis.forEach { args += listOf("-t", it) }
    args += listOf(
        "-P", "29", "-o", layout.buildDirectory.dir(out).get().asFile.path,
        "build", "-p", "todont-android", "--profile", "android",
    )
    commandLine(args)
    // Cargo decides what's stale; always ask it.
    outputs.upToDateWhen { false }
}

// The emulator is x86_64; the phone is arm64.
val cargoDebug = cargoTask("cargoDebug", "rust/debug", listOf("arm64-v8a", "x86_64"))
val cargoRelease = cargoTask("cargoRelease", "rust/release", listOf("arm64-v8a"))

tasks.matching { it.name == "preDebugBuild" }.configureEach { dependsOn(cargoDebug) }
tasks.matching { it.name == "preReleaseBuild" }.configureEach { dependsOn(cargoRelease) }
