import javax.inject.Inject

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// The repository root: the Rust workspace, with Cargo.toml and target\.
val repo: Directory = rootProject.layout.projectDirectory.dir("..")

/// The same version as the PC app: [workspace.package] in Cargo.toml.
val antarshareVersion: String = repo.file("Cargo.toml").asFile.readLines()
    .first { it.trim().startsWith("version =") }
    .substringAfter('"').substringBefore('"')

/// Android's version number, which must grow with every release: major × 100
/// + minor × 10 + patch, so 0.1.7 is 17 and 1.0.0 is 100. Minor and patch
/// therefore stay below 10.
val antarshareVersionCode: Int = antarshareVersion.split('.').map { it.toInt() }.let { (major, minor, patch) ->
    require(minor in 0..9 && patch in 0..9) {
        "Version $antarshareVersion: minor and patch must be 0-9 for Android's version number (see docs/building.md#signing)"
    }
    major * 100 + minor * 10 + patch
}

/// The release key and its passwords, from ~/.gradle/gradle.properties: never
/// in the repository (docs/building.md#signing).
val releaseKeyProperties = listOf(
    "antarshare.keystore", "antarshare.keystorePassword", "antarshare.keyAlias", "antarshare.keyPassword",
)
val releaseKey: Map<String, String> = releaseKeyProperties
    .mapNotNull { name -> providers.gradleProperty(name).orNull?.let { name to it } }
    .toMap()

android {
    namespace = "in.drhost.antarshare"
    compileSdk {
        version = release(37)
    }
    // Strips the Rust library when packaging (see docs/building.md#android).
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "in.drhost.antarshare"
        minSdk = 31
        targetSdk = 36
        versionCode = antarshareVersionCode
        versionName = antarshareVersion

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        create("release") {
            if (releaseKey.size == releaseKeyProperties.size) {
                storeFile = file(releaseKey.getValue("antarshare.keystore"))
                storePassword = releaseKey.getValue("antarshare.keystorePassword")
                keyAlias = releaseKey.getValue("antarshare.keyAlias")
                keyPassword = releaseKey.getValue("antarshare.keyPassword")
            }
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.getByName("release")
            // Only phones the Rust library is built for: other libraries
            // bring copies for every ABI, which would let a 32-bit phone
            // install the app and then fail to start it.
            ndk { abiFilters += "arm64-v8a" }
            // The whole app: limiting it to the libraries (packageScope)
            // moved Kotlin classes out of reach of their subclasses, and the
            // release crashed at start with an IllegalAccessError.
            optimization {
                enable = true
            }
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
    buildFeatures {
        compose = true
    }
}

/// Builds `antarshare-android` with cargo-ndk into a jniLibs folder. Always
/// runs: Cargo knows what changed and finishes at once when nothing did.
abstract class CargoNdk : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val sdkDir: Property<String>
    @get:Input abstract val repoDir: Property<String>
    @get:OutputDirectory abstract val jniLibs: DirectoryProperty

    init {
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        // Drops a library for an ABI no longer built (e.g. the emulator's).
        jniLibs.get().asFile.deleteRecursively()
        exec.exec {
            workingDir(repoDir.get())
            environment("ANDROID_HOME", sdkDir.get())
            // The binding generator reads the library's symbols.
            environment("CARGO_PROFILE_RELEASE_STRIP", "debuginfo")
            commandLine(
                listOf("cargo", "ndk") + abis.get().flatMap { listOf("-t", it) } +
                    listOf("-o", jniLibs.get().asFile.absolutePath, "build", "--release", "-p", "antarshare-android")
            )
        }
    }
}

/// The Kotlin bindings, from the arm64 library just built.
abstract class UniffiKotlin : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Input abstract val repoDir: Property<String>
    @get:InputDirectory abstract val jniLibs: DirectoryProperty
    @get:OutputDirectory abstract val outDir: DirectoryProperty

    @TaskAction
    fun generate() {
        val out = outDir.get().asFile
        out.deleteRecursively()
        out.mkdirs()
        // Built first and run directly: through `cargo run` the generator's
        // `cargo metadata` waits for the lock `cargo run` holds.
        exec.exec {
            workingDir(repoDir.get())
            commandLine("cargo", "build", "-p", "uniffi-bindgen")
        }
        val windows = System.getProperty("os.name").startsWith("Windows")
        val generator = File(repoDir.get(), "target/debug/uniffi-bindgen" + if (windows) ".exe" else "")
        exec.exec {
            workingDir(repoDir.get())
            commandLine(
                generator.absolutePath, "generate",
                "--library", jniLibs.get().file("arm64-v8a/libantarshare_android.so").asFile.absolutePath,
                "--language", "kotlin", "--no-format",
                "--out-dir", out.absolutePath,
            )
        }
    }
}

// A release is never built unsigned: without the key's properties it stops here.
val checkReleaseKey = tasks.register("checkReleaseKey") {
    val missing = releaseKeyProperties - releaseKey.keys
    doLast {
        if (missing.isNotEmpty()) {
            throw GradleException(
                "The release key isn't set up. Add ${missing.joinToString()} to " +
                    "%USERPROFILE%\\.gradle\\gradle.properties (see docs/building.md#signing).",
            )
        }
    }
}
tasks.matching { it.name == "preReleaseBuild" }.configureEach { dependsOn(checkReleaseKey) }

/// `gradlew releaseApk`: the signed release as AntarShare-<version>.apk in
/// dist\ and website\downloads\.
tasks.register<Copy>("releaseApk") {
    dependsOn("assembleRelease")
    // Plain values only: the configuration cache can't keep script objects.
    val name = "AntarShare-$antarshareVersion.apk"
    val apk = repo.file("dist/$name").asFile
    val website = repo.file("website/downloads/$name").asFile
    from(layout.buildDirectory.file("outputs/apk/release/app-release.apk"))
    rename { name }
    into(apk.parentFile)
    doLast {
        apk.copyTo(website, overwrite = true)
        println("Built ${apk.path} and copied it to website\\downloads")
    }
}

androidComponents {
    onVariants { variant ->
        val name = variant.name.replaceFirstChar { it.uppercase() }
        // Phones are 64-bit ARM. The x86_64 emulator only with -Pemulator
        // (or emulator=true in gradle.properties), and only in debug builds.
        val emulator = providers.gradleProperty("emulator").map { it != "false" }.getOrElse(false)
        val abis = if (variant.buildType == "debug" && emulator) listOf("arm64-v8a", "x86_64") else listOf("arm64-v8a")
        val cargo = tasks.register<CargoNdk>("cargoNdk$name") {
            this.abis.set(abis)
            sdkDir.set(androidComponents.sdkComponents.sdkDirectory.map { it.asFile.absolutePath })
            repoDir.set(repo.asFile.absolutePath)
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargo, CargoNdk::jniLibs)
        val bindings = tasks.register<UniffiKotlin>("uniffiKotlin$name") {
            repoDir.set(repo.asFile.absolutePath)
            jniLibs.set(cargo.flatMap { it.jniLibs })
        }
        variant.sources.kotlin?.addGeneratedSourceDirectory(bindings, UniffiKotlin::outDir)
    }
}

dependencies {
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    // The uniffi bindings call the Rust library through JNA.
    implementation(libs.jna) {
        artifact { type = "aar" }
    }
    testImplementation(libs.junit)
    androidTestImplementation(platform(libs.androidx.compose.bom))
    androidTestImplementation(libs.androidx.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.espresso.core)
    androidTestImplementation(libs.androidx.junit)
    debugImplementation(libs.androidx.compose.ui.test.manifest)
    debugImplementation(libs.androidx.compose.ui.tooling)
}
