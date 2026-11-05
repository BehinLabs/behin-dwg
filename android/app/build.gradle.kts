import java.util.zip.CRC32
import java.util.zip.ZipFile

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

/**
 * The SHX fonts the app ships: every `.shx` in [archive], flat, as the assets
 * `shx/<name>`, and `shx/index.txt` listing them (`name<TAB>size<TAB>crc32`)
 * for the app to copy them out and tell when its copy is stale. A file the
 * same as one already taken, under a name that normalises alike
 * (`SAS_____.SHX` and `SAS.SHX`), is left out: the renderer finds it anyway.
 *
 * [mode] (the `shxFonts` Gradle property): `all` (the default), `free`
 * (without the fonts named in [autodesk]) or `none` (no fonts, no index).
 *
 * The archive is not in git (its fonts are not ours to license): without it a
 * debug build ships no fonts and says so, and a [required] (release) build
 * that asks for fonts fails.
 */
abstract class BundleShxFonts : DefaultTask() {
    /** Unset when the archive is not there. */
    @get:Optional
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val archive: RegularFileProperty

    /** Where the archive was looked for, for the messages. */
    @get:Input
    abstract val archivePath: Property<String>

    @get:Input
    abstract val required: Property<Boolean>

    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val autodesk: RegularFileProperty

    @get:Input
    abstract val mode: Property<String>

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun bundle() {
        val mode = mode.get()
        if (mode !in setOf("all", "free", "none")) {
            throw GradleException("shxFonts must be all, free or none, not \"$mode\"")
        }
        val out = outputDir.get().asFile.resolve("shx")
        out.deleteRecursively()
        if (mode == "none") {
            logger.lifecycle("SHX fonts: none bundled (shxFonts=none)")
            return
        }
        if (!archive.isPresent) {
            val missing = "no SHX font archive at ${archivePath.get()} (shxFonts=$mode)"
            if (required.get()) {
                throw GradleException(
                    "$missing: put fonts.zip there, pass -PshxFontsZip=<path>, or build with -PshxFonts=none",
                )
            }
            logger.warn("warning: $missing: this build ships no SHX fonts")
            return
        }
        if (!out.mkdirs()) throw GradleException("cannot create $out")
        val excluded: Set<String> = if (mode == "free") {
            autodesk.get().asFile.readLines()
                .map { it.substringBefore('#').trim().lowercase() }
                .filter { it.isNotEmpty() }
                .toSet()
        } else {
            emptySet()
        }
        val unmatched = excluded.toMutableSet()
        var left = 0
        // As the renderer's `norm_font_name`: letters and digits of the stem.
        fun norm(name: String) = name.lowercase().removeSuffix(".shx").filter { it.isLetterOrDigit() }
        val taken = HashMap<String, MutableList<ByteArray>>()
        val names = HashSet<String>()
        val index = StringBuilder()
        var dropped = 0
        ZipFile(archive.get().asFile).use { zip ->
            val entries = zip.entries().asSequence()
                .filter { !it.isDirectory && it.name.endsWith(".shx", ignoreCase = true) }
                .sortedBy { it.name.substringAfterLast('/').lowercase() }
            for (e in entries) {
                val name = e.name.substringAfterLast('/')
                if (name.isEmpty() || name.startsWith(".") || name.contains('\\') || name.any { it < ' ' }) {
                    throw GradleException("unsafe font name in ${archive.get()}: ${e.name}")
                }
                if (!names.add(name.lowercase())) {
                    throw GradleException("two fonts named $name (case aside) in ${archive.get()}")
                }
                val stem = name.substring(0, name.length - ".shx".length).lowercase()
                if (stem in excluded) {
                    unmatched -= stem
                    left++
                    continue
                }
                val bytes = zip.getInputStream(e).use { it.readBytes() }
                val same = taken.getOrPut(norm(name)) { mutableListOf() }
                if (same.any { it.contentEquals(bytes) }) {
                    dropped++
                    continue
                }
                same += bytes
                out.resolve(name).writeBytes(bytes)
                val crc = CRC32().apply { update(bytes) }.value
                index.append(name).append('\t').append(bytes.size).append('\t').append(crc).append('\n')
            }
        }
        if (unmatched.isNotEmpty()) {
            throw GradleException("${autodesk.get()} names fonts not in ${archive.get()}: ${unmatched.sorted()}")
        }
        if (index.isEmpty()) throw GradleException("no .shx fonts in ${archive.get()}")
        out.resolve("index.txt").writeText(index.toString())
        logger.lifecycle(
            "SHX fonts ($mode): ${index.lines().size - 1} bundled, $dropped duplicates and $left Autodesk fonts left out",
        )
    }
}

// fonts.zip is kept out of git (see .gitignore): app/fonts.zip, or -PshxFontsZip=<path>.
val shxFontsZip: Provider<RegularFile> = layout.file(providers.gradleProperty("shxFontsZip").map { file(it) })
    .orElse(layout.projectDirectory.file("fonts.zip"))

androidComponents {
    onVariants { variant ->
        val task = tasks.register<BundleShxFonts>("bundleShxFonts${variant.name.replaceFirstChar { it.uppercase() }}") {
            archive.set(shxFontsZip.filter { it.asFile.isFile })
            archivePath.set(shxFontsZip.map { it.asFile.path })
            required.set(variant.buildType == "release")
            autodesk.set(layout.projectDirectory.file("fonts-autodesk.txt"))
            mode.set(providers.gradleProperty("shxFonts").orElse("all"))
            outputDir.set(layout.buildDirectory.dir("generated/shx-assets/${variant.name}"))
        }
        variant.sources.assets?.addGeneratedSourceDirectory(task, BundleShxFonts::outputDir)
    }
}

android {
    namespace = "ir.behinlabs.cadviewer"
    compileSdk = 37

    defaultConfig {
        applicationId = "ir.behinlabs.cadviewer"
        minSdk = 24
        targetSdk = 36
        versionCode = 1
        versionName = "0.2"
    }

    // Signing comes from the environment (build-release.sh sets it), never from
    // a file in the repository: without it the release APK is left unsigned.
    val keystore = System.getenv("CAD_KEYSTORE")
    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("CAD_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("CAD_KEY_ALIAS")
                keyPassword = System.getenv("CAD_KEY_PASSWORD") ?: System.getenv("CAD_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            if (keystore != null) signingConfig = signingConfigs.getByName("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    // res/xml/_generated_res_locale_config.xml lists every values-<lang> folder, so
    // the system's per-app language screen offers exactly the translations shipped.
    androidResources {
        generateLocaleConfig = true
    }

    buildFeatures {
        compose = true
    }
}

dependencies {
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.core.splashscreen)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons)
    // The UniFFI bindings call libdwg_android.so through JNA. The @aar
    // artifact bundles libjnidispatch.so for Android; the jar does not.
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    testImplementation(libs.junit)
}
