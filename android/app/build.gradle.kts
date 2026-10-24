plugins {
    id("com.android.application")
}

android {
    namespace = "dev.dwg.viewer"
    compileSdk = 36

    defaultConfig {
        applicationId = "dev.dwg.viewer"
        minSdk = 24
        targetSdk = 35
        versionCode = 1
        versionName = "0.1"
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // The UniFFI bindings call libdwg_android.so through JNA.
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}
