plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// The fonts the app ships (buildSrc/src/main/kotlin/BundleFonts.kt). fonts.zip
// is kept out of git (see .gitignore): app/fonts.zip, or -PfontsZip=<path>.
// -Pfonts=all|free|none. The names before 2026-11 (shxFontsZip, shxFonts)
// still work.
val fontsZip: Provider<RegularFile> = layout.file(
    providers.gradleProperty("fontsZip").orElse(providers.gradleProperty("shxFontsZip")).map { file(it) },
).orElse(layout.projectDirectory.file("fonts.zip"))
val fontsMode: Provider<String> =
    providers.gradleProperty("fonts").orElse(providers.gradleProperty("shxFonts")).orElse("all")

androidComponents {
    onVariants { variant ->
        val task = tasks.register<BundleFonts>("bundleFonts${variant.name.replaceFirstChar { it.uppercase() }}") {
            archive.set(fontsZip.filter { it.asFile.isFile })
            archivePath.set(fontsZip.map { it.asFile.path })
            required.set(variant.buildType == "release")
            free.from(fileTree("fonts-free") { include("*.ttf", "*.otf", "*.ttc") })
            extraFonts.from(fileTree("src/main/res/font") { include("*.ttf") })
            nonfree.set(layout.projectDirectory.file("fonts-nonfree.txt"))
            mode.set(fontsMode)
            outputDir.set(layout.buildDirectory.dir("generated/font-assets/${variant.name}"))
        }
        variant.sources.assets?.addGeneratedSourceDirectory(task, BundleFonts::outputDir)
    }
}

android {
    namespace = "ir.behinlabs.cadviewer"
    compileSdk = 37

    defaultConfig {
        applicationId = "ir.behinlabs.cadviewer"
        minSdk = 24
        targetSdk = 36
        versionCode = 2
        versionName = "1.0"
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
