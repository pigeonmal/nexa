plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "dev.nexa.runtime.portable.check"
    compileSdk = 37
    ndkVersion = "28.2.13676358"
    defaultConfig {
        applicationId = "dev.nexa.runtime.portable.check"
        versionCode = 1
        versionName = "1.0"
        minSdk = 24
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += "arm64-v8a" }
        externalNativeBuild {
            cmake {
                arguments += listOf(
                    "-DNEXA_RUNTIME_FFI_INCLUDE=${providers.gradleProperty("nexaFfiInclude").get()}",
                    "-DNEXA_RUNTIME_FFI_LIB=${providers.gradleProperty("nexaFfiLib").get()}",
                )
            }
        }
    }
    buildFeatures { compose = true }
    sourceSets.getByName("main").assets.directories.add("src/androidTest/assets")
    externalNativeBuild {
        cmake {
            path = file(providers.gradleProperty("nexaPortableCmake").get())
            version = "3.22.1"
        }
    }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
}

kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3:1.5.0-beta01")
    implementation("androidx.navigation:navigation-compose:2.9.8")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    testImplementation("junit:junit:4.13.2")
}

// Optional native parity fixture: the ABI 6 extraction .nxb lives beside the
// compiler fixtures in the repo. Derive the repo root from the required FFI
// include property so JVM tests can read the exact committed bytes instead of
// a duplicated copy.
tasks.withType<org.gradle.api.tasks.testing.Test>().configureEach {
    providers.gradleProperty("nexaFfiInclude").orNull?.let { includePath ->
        var repoRoot = file(includePath)
        repeat(3) { repoRoot = repoRoot.parentFile }
        systemProperty(
            "nexa.extractionFixture",
            File(repoRoot, "crates/nexa-compiler/tests/fixtures/portable-extraction-abi6.nxb").absolutePath,
        )
    }
}
