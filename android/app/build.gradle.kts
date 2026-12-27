import org.gradle.process.ExecOperations
import javax.inject.Inject

plugins {
    id("com.android.application")
}

val workspace: Directory = rootProject.layout.projectDirectory.dir("..")

/** The value of `key` under `[table]` of a TOML file, enough for our own files. */
fun toml(file: String, table: String, key: String): String {
    val text = providers.fileContents(workspace.file(file)).asText.get()
    val lines = text.substringAfter("\n$table\n").substringBefore("\n[").lines()
    val line = lines.firstOrNull { it.startsWith("$key = ") } ?: error("No $key in $file")
    return line.substringAfter('"').substringBefore('"')
}

/** Grows with the version, as Android wants it for an update: 0.2.13 gives 2013. */
fun versionCode(version: String): Int {
    val (major, minor, patch) = version.substringBefore('-').split('.').map(String::toInt)
    check(minor < 1000 && patch < 1000) { "No room for $version" }
    return major * 1_000_000 + minor * 1000 + patch
}

/** Gradle must take the version that Cargo chose. */
val verifierVersion: String = providers.fileContents(workspace.file("Cargo.lock")).asText.get()
    .substringAfter("name = \"rustls-platform-verifier-android\"\nversion = \"")
    .substringBefore('"')

android {
    namespace = "app.rustycrew"
    compileSdk = 37
    buildToolsVersion = "37.0.0"
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "app.rustycrew"
        minSdk = 31
        targetSdk = 37
        versionName = toml("Cargo.toml", "[workspace.package]", "version")
        versionCode = versionCode(versionName.orEmpty())
        // Another address, to try an update without a release: `-Preleases=http://…`.
        val releases = providers.gradleProperty("releases")
            .getOrElse("https://api.github.com/repos/TuroYT/rustycrew/releases/latest")
        buildConfigField("String", "RELEASES", "\"$releases\"")
        // Only what the core is built for: JNA brings other processors.
        ndk { abiFilters += setOf("arm64-v8a", "x86_64") }
    }

    buildFeatures {
        buildConfig = true
    }

    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    lint {
        warningsAsErrors = true
        // Newer versions are taken on purpose, not when a build happens to see one.
        disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion")
        // Checks inside a library that the library itself has to renew.
        disable += "ObsoleteLintCustomCheck"
    }
}

dependencies {
    // Named by the generated Kotlin.
    compileOnly("androidx.annotation:annotation:1.11.0")
    // CameraX and ZXing read pairing codes without Google's services.
    implementation("androidx.activity:activity-ktx:1.13.1")
    implementation("androidx.camera:camera-camera2:1.7.0")
    implementation("androidx.camera:camera-lifecycle:1.7.0")
    implementation("androidx.camera:camera-view:1.7.0")
    implementation("androidx.webkit:webkit:1.18.0")
    implementation("com.google.zxing:core:3.6.0")
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("org.rustls:rustls-platform-verifier:$verifierVersion")
    testImplementation("junit:junit:4.13.2")
}

/** Builds `crates/mobile` for each processor. Cargo knows by itself what has changed. */
@DisableCachingByDefault(because = "Cargo has its own cache")
abstract class BuildCore @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Input abstract val ndk: Property<String>
    @get:Input abstract val minSdk: Property<Int>
    @get:OutputDirectory abstract val libraries: DirectoryProperty

    init {
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        exec.exec {
            workingDir(workspace)
            environment("ANDROID_NDK_HOME", ndk.get())
            // The names are needed to write the Kotlin side. Gradle strips the libraries later.
            environment("CARGO_PROFILE_RELEASE_STRIP", "none")
            commandLine(
                "cargo", "ndk", "-t", "arm64-v8a", "-t", "x86_64",
                "-P", minSdk.get(), "-o", libraries.get().asFile,
                "build", "--release", "-p", "rustycrew-mobile",
            )
        }
    }
}

/** Writes the Kotlin side of the core from the library itself. */
@CacheableTask
abstract class WriteBindings @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Internal abstract val workspace: DirectoryProperty
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val libraries: DirectoryProperty
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val config: RegularFileProperty
    @get:OutputDirectory abstract val sources: DirectoryProperty

    @TaskAction
    fun write() {
        exec.exec {
            workingDir(workspace)
            commandLine(
                "cargo", "run", "--quiet", "-p", "rustycrew-mobile",
                "--features", "bindgen", "--bin", "uniffi-bindgen", "--",
                "generate", "--language", "kotlin", "--no-format",
                "--out-dir", sources.get().asFile,
                libraries.file("arm64-v8a/librustycrew_mobile.so").get().asFile,
            )
        }
    }
}

/** Builds the web client. The page of the app is the one of its own version. */
@DisableCachingByDefault(because = "Cargo has its own cache")
abstract class BuildPage @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Internal abstract val client: DirectoryProperty
    @get:OutputDirectory abstract val assets: DirectoryProperty

    init {
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        exec.exec {
            workingDir(client)
            commandLine("trunk", "build", "--release", "--dist", assets.dir("web").get().asFile)
        }
    }
}

/** Puts the licences into the app: ours, and with `-Plicenses=FILE` those of its Rust crates. */
@CacheableTask
abstract class CopyLicenses @Inject constructor(private val files: FileSystemOperations) : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val texts: ConfigurableFileCollection
    @get:OutputDirectory abstract val assets: DirectoryProperty

    @TaskAction
    fun copy() {
        files.sync {
            from(texts)
            into(assets.dir("licenses"))
        }
    }
}

val copyLicenses = tasks.register<CopyLicenses>("copyLicenses") {
    texts.from(workspace.file("LICENSE"), workspace.file("NOTICE"))
    texts.from(providers.gradleProperty("licenses").map { listOf(workspace.file(it)) }.orElse(emptyList()))
}

val buildPage = tasks.register<BuildPage>("buildPage") {
    client = workspace.dir("crates/web")
}

val buildCore = tasks.register<BuildCore>("buildCore") {
    workspace = project.rootProject.layout.projectDirectory.dir("..")
    minSdk = android.defaultConfig.minSdk
    ndk = androidComponents.sdkComponents.ndkDirectory.map { it.asFile.path }
}

val writeBindings = tasks.register<WriteBindings>("writeBindings") {
    workspace = project.rootProject.layout.projectDirectory.dir("..")
    libraries = buildCore.flatMap { it.libraries }
    config = workspace.file("crates/mobile/uniffi.toml")
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(buildCore, BuildCore::libraries)
        variant.sources.assets?.addGeneratedSourceDirectory(buildPage, BuildPage::assets)
        variant.sources.assets?.addGeneratedSourceDirectory(copyLicenses, CopyLicenses::assets)
        variant.sources.kotlin?.addGeneratedSourceDirectory(writeBindings, WriteBindings::sources)
    }
}
