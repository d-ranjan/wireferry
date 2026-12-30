import java.io.ByteArrayOutputStream
import javax.inject.Inject

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// The repository root: the Rust workspace, with Cargo.toml and target\.
val repo: Directory = rootProject.layout.projectDirectory.dir("..")

val cargoToml: List<String> = repo.file("Cargo.toml").asFile.readLines()

/// The same version as the PC app: [workspace.package] in Cargo.toml.
val wireferryVersion: String = cargoToml
    .first { it.trim().startsWith("version =") }
    .substringAfter('"').substringBefore('"')

/// Android's version number, which must grow with every release: major × 100
/// + minor × 10 + patch, so 0.1.7 is 17 and 1.0.0 is 100. Minor and patch
/// therefore stay below 10. Written out in Cargo.toml, where F-Droid reads it.
val wireferryVersionCode: Int = wireferryVersion.split('.').map { it.toInt() }.let { (major, minor, patch) ->
    require(minor in 0..9 && patch in 0..9) {
        "Version $wireferryVersion: minor and patch must be 0-9 for Android's version number (see docs/building.md#signing)"
    }
    val code = major * 100 + minor * 10 + patch
    val written = cargoToml.first { it.startsWith("version-code =") }.substringAfter('=').trim().toInt()
    require(written == code) {
        "Cargo.toml: version-code must be $code for version $wireferryVersion, not $written"
    }
    code
}

/// -Punsigned: the release without a signature, as F-Droid and the Android app
/// workflow build it. `releaseApk` signs it (docs/building.md#signing).
val unsigned: Boolean = providers.gradleProperty("unsigned").isPresent

/// The release key and its passwords, from ~/.gradle/gradle.properties: never
/// in the repository (docs/building.md#signing).
val releaseKeyProperties = listOf(
    "wireferry.keystore", "wireferry.keystorePassword", "wireferry.keyAlias", "wireferry.keyPassword",
)
val releaseKey: Map<String, String> = releaseKeyProperties
    .mapNotNull { name -> providers.gradleProperty(name).orNull?.let { name to it } }
    .toMap()

android {
    namespace = "in.drhost.wireferry"
    compileSdk {
        version = release(37)
    }
    // Strips the Rust library when packaging (see docs/building.md#android).
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "in.drhost.wireferry"
        minSdk = 31
        targetSdk = 36
        versionCode = wireferryVersionCode
        versionName = wireferryVersion

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        create("release") {
            if (releaseKey.size == releaseKeyProperties.size) {
                storeFile = file(releaseKey.getValue("wireferry.keystore"))
                storePassword = releaseKey.getValue("wireferry.keystorePassword")
                keyAlias = releaseKey.getValue("wireferry.keyAlias")
                keyPassword = releaseKey.getValue("wireferry.keyPassword")
            }
        }
    }

    buildTypes {
        release {
            signingConfig = if (unsigned) null else signingConfigs.getByName("release")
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
    // A list of the libraries that only Google can read; F-Droid refuses it.
    dependenciesInfo {
        includeInApk = false
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
    buildFeatures {
        compose = true
    }
}

/// Builds `wireferry-android` with cargo-ndk into a jniLibs folder. Always
/// runs: Cargo knows what changed and finishes at once when nothing did.
abstract class CargoNdk : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val sdkDir: Property<String>
    @get:Input abstract val ndkDir: Property<String>
    @get:Input abstract val cargoHome: Property<String>
    @get:Input abstract val repoDir: Property<String>
    @get:Input abstract val reproducible: Property<Boolean>
    @get:OutputDirectory abstract val jniLibs: DirectoryProperty

    init {
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        // Drops a library for an ABI no longer built (e.g. the emulator's).
        jniLibs.get().asFile.deleteRecursively()
        // Where Rust's own source is, if installed, and the name Rust gives it
        // where it isn't.
        val rustSource = "${rustc("--print", "sysroot")}/lib/rustlib/src/rust"
        val rustCommit = rustc("-vV").lines().first { it.startsWith("commit-hash: ") }.substringAfter(": ")
        exec.exec {
            // Where rust-toolchain.toml is, here and below.
            workingDir(File(repoDir.get(), "android"))
            environment("ANDROID_HOME", sdkDir.get())
            // This NDK, not the newest one or one the computer names.
            environment("ANDROID_NDK_HOME", ndkDir.get())
            // Panic messages name source files. Without the folders of this
            // computer, every computer builds the same library.
            environment(
                "CARGO_ENCODED_RUSTFLAGS",
                listOf(
                    "--remap-path-prefix=${cargoHome.get()}=/cargo",
                    "--remap-path-prefix=${repoDir.get()}=/wireferry",
                    "--remap-path-prefix=$rustSource=/rustc/$rustCommit",
                ).joinToString("\u001f"),
            )
            // Slower to build, but nothing depends on how the work is split.
            if (reproducible.get()) environment("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1")
            // The binding generator reads the library's symbols.
            environment("CARGO_PROFILE_RELEASE_STRIP", "debuginfo")
            commandLine(
                listOf("cargo", "ndk") + abis.get().flatMap { listOf("-t", it) } +
                    listOf("-o", jniLibs.get().asFile.absolutePath, "build", "--release", "-p", "wireferry-android")
            )
        }
    }

    private fun rustc(vararg options: String): String {
        val out = ByteArrayOutputStream()
        exec.exec {
            workingDir(File(repoDir.get(), "android"))
            commandLine(listOf("rustc") + options)
            standardOutput = out
        }
        return out.toString().trim()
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
            workingDir(File(repoDir.get(), "android"))
            commandLine("cargo", "build", "-p", "uniffi-bindgen")
        }
        val windows = System.getProperty("os.name").startsWith("Windows")
        val generator = File(repoDir.get(), "target/debug/uniffi-bindgen" + if (windows) ".exe" else "")
        exec.exec {
            workingDir(File(repoDir.get(), "android"))
            commandLine(
                generator.absolutePath, "generate",
                "--library", jniLibs.get().file("arm64-v8a/libwireferry_android.so").asFile.absolutePath,
                "--language", "kotlin", "--no-format",
                "--out-dir", out.absolutePath,
            )
        }
    }
}

// Without the key's properties a release stops here, unless -Punsigned asks for
// one without a signature.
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
if (!unsigned) tasks.matching { it.name == "preReleaseBuild" }.configureEach { dependsOn(checkReleaseKey) }

/// Signs an APK with the release key.
abstract class SignApk : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Internal abstract val unsignedApk: RegularFileProperty
    @get:Internal abstract val signedApk: RegularFileProperty
    @get:Internal abstract val apksigner: RegularFileProperty
    @get:Internal abstract val key: MapProperty<String, String>

    @TaskAction
    fun sign() {
        val input = unsignedApk.get().asFile
        val output = signedApk.get().asFile
        if (!input.exists()) {
            throw GradleException(
                "${input.path} is missing. The Android app workflow on GitHub builds it " +
                    "(see docs/building.md#signing).",
            )
        }
        val java = File(System.getProperty("java.home"), "bin/java").path
        exec.exec {
            environment("WIREFERRY_STORE_PASSWORD", key.get().getValue("wireferry.keystorePassword"))
            environment("WIREFERRY_KEY_PASSWORD", key.get().getValue("wireferry.keyPassword"))
            commandLine(
                java, "-jar", apksigner.get().asFile.path, "sign",
                "--ks", key.get().getValue("wireferry.keystore"),
                "--ks-key-alias", key.get().getValue("wireferry.keyAlias"),
                "--ks-pass", "env:WIREFERRY_STORE_PASSWORD",
                "--key-pass", "env:WIREFERRY_KEY_PASSWORD",
                // F-Droid puts this signature on its own build, which only
                // fits if signing moves nothing in the file.
                "--alignment-preserved", "true",
                "--v4-signing-enabled", "false",
                "--out", output.path, input.path,
            )
        }
        exec.exec { commandLine(java, "-jar", apksigner.get().asFile.path, "verify", output.path) }
        println("Signed ${output.path}")
    }
}

/// `gradlew releaseApk`: signs dist\WireFerry-<version>-unsigned.apk, which the
/// Android app workflow built, as dist\WireFerry-<version>.apk, the file attached
/// to the GitHub release. Not built here: F-Droid publishes it only if its own
/// build, on Linux, comes out the same.
tasks.register<SignApk>("releaseApk") {
    dependsOn(checkReleaseKey)
    unsignedApk.set(repo.file("dist/WireFerry-$wireferryVersion-unsigned.apk"))
    signedApk.set(repo.file("dist/WireFerry-$wireferryVersion.apk"))
    apksigner.set(
        androidComponents.sdkComponents.sdkDirectory.map {
            it.file("build-tools/${android.buildToolsVersion}/lib/apksigner.jar")
        },
    )
    key.set(releaseKey)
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
            ndkDir.set(androidComponents.sdkComponents.sdkDirectory.map { it.dir("ndk/${android.ndkVersion}").asFile.absolutePath })
            cargoHome.set(
                providers.environmentVariable("CARGO_HOME")
                    .orElse(providers.systemProperty("user.home").map { File(it, ".cargo").absolutePath }),
            )
            reproducible.set(unsigned)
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
