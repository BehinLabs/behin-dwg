plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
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
