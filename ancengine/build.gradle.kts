import org.gradle.api.tasks.Exec

plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.android)
}

val rustOutput = layout.buildDirectory.dir("rustJniLibs")
val compileRustDsp by tasks.registering(Exec::class) {
    workingDir(layout.projectDirectory.dir("src/main/rust"))
    environment("CARGO_TARGET_DIR", layout.buildDirectory.dir("cargo-target").get().asFile.absolutePath)
    commandLine(
        "cargo", "ndk",
        "-t", "arm64-v8a",
        "-t", "armeabi-v7a",
        "-t", "x86_64",
        "-o", rustOutput.get().asFile.absolutePath,
        "build", "--release"
    )
    inputs.dir(layout.projectDirectory.dir("src/main/rust"))
    outputs.dir(rustOutput)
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
