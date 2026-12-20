plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "io.github.danielwu05.chronos"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "io.github.danielwu05.chronos"
        minSdk = 26
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    signingConfigs {
        create("release") {
            val ksPath = System.getenv("CHRONOS_ANDROID_KEYSTORE_PATH")?.trim().orEmpty()
            val ksPass = System.getenv("CHRONOS_ANDROID_KEYSTORE_PASSWORD").orEmpty()
            val kAlias = System.getenv("CHRONOS_ANDROID_KEY_ALIAS")?.trim().orEmpty()
            val kPass = System.getenv("CHRONOS_ANDROID_KEY_PASSWORD").orEmpty()
            val anySet = listOf(ksPath, ksPass, kAlias, kPass).any { it.isNotEmpty() }
            val allSet = listOf(ksPath, ksPass, kAlias, kPass).all { it.isNotEmpty() }
            if (anySet && !allSet) {
                throw org.gradle.api.GradleException(
                    "Configuração parcial de assinatura Android: defina todas as 4 variáveis CHRONOS_ANDROID_*.",
                )
            }
            if (allSet) {
                val ksFile = file(ksPath)
                if (!ksFile.exists()) {
                    throw org.gradle.api.GradleException(
                        "Keystore Android não encontrado em CHRONOS_ANDROID_KEYSTORE_PATH.",
                    )
                }
                storeFile = ksFile
                storePassword = ksPass
                keyAlias = kAlias
                keyPassword = kPass
            }
        }
    }

    buildTypes {
        release {
            val hasReleaseSigning = !System.getenv("CHRONOS_ANDROID_KEYSTORE_PATH").isNullOrBlank()
            if (!hasReleaseSigning && System.getenv("CHRONOS_ANDROID_REQUIRE_RELEASE_SIGNING") == "true") {
                throw org.gradle.api.GradleException(
                    "CHRONOS_ANDROID_REQUIRE_RELEASE_SIGNING=true mas as variáveis de assinatura Android estão ausentes.",
                )
            }
            signingConfig = if (hasReleaseSigning) {
                signingConfigs.getByName("release")
            } else {
                // Local dev release builds fall back to debug signing when no keystore env vars are set.
                signingConfigs.getByName("debug")
            }
        }
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}

dependencies {
    testImplementation("junit:junit:4.13.2")
}
