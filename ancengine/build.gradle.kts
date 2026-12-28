import org.gradle.api.tasks.Exec

plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.android)
}

val rustTargetDir = layout.buildDirectory.dir("cargo-target")
val compileRustDsp by tasks.registering(Exec::class) {
    workingDir(layout.projectDirectory.dir("src/main/rust"))
    environment("CARGO_TARGET_DIR", rustTargetDir.get().asFile.absolutePath)
    commandLine(
        "cargo", "ndk",
        "-t", "arm64-v8a",
        "-t", "armeabi-v7a",
        "-t", "x86_64",
        "-t", "x86",
        "build", "--release", "--locked"
    )
    inputs.dir(layout.projectDirectory.dir("src/main/rust"))
    outputs.dir(rustTargetDir)
}

tasks.named("preBuild").configure {
    dependsOn(compileRustDsp)
}

android {
    namespace = "com.bted.ahsilence.ancengine"
    compileSdk = libs.versions.compileSdk.get().toInt()
    ndkVersion = libs.versions.ndk.get()

    defaultConfig {
        minSdk = libs.versions.minSdk.get().toInt()
        externalNativeBuild {
            cmake {
                arguments("-DANDROID_STL=c++_shared")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }

    kotlinOptions {
        jvmTarget = "11"
    }

    buildFeatures {
        prefab = true
    }

    externalNativeBuild {
        cmake {
            path = file("src/main/cpp/CMakeLists.txt")
            version = libs.versions.cmake.get()
        }
    }
}

dependencies {
    implementation(libs.oboe)
}
