cmake_minimum_required(VERSION 3.22.1)

project("ancengine" LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(CMAKE_CXX_FLAGS_RELEASE "${CMAKE_CXX_FLAGS_RELEASE} -O3 -fno-math-errno")

find_package(oboe REQUIRED CONFIG)

if(ANDROID_ABI STREQUAL "arm64-v8a")
    set(RUST_TARGET_TRIPLE "aarch64-linux-android")
elseif(ANDROID_ABI STREQUAL "armeabi-v7a")
    set(RUST_TARGET_TRIPLE "armv7-linux-androideabi")
elseif(ANDROID_ABI STREQUAL "x86_64")
    set(RUST_TARGET_TRIPLE "x86_64-linux-android")
elseif(ANDROID_ABI STREQUAL "x86")
    set(RUST_TARGET_TRIPLE "i686-linux-android")
else()
    message(FATAL_ERROR "Unsupported Android ABI for Rust DSP: ${ANDROID_ABI}")
endif()

set(RUST_DSP_LIB "${CMAKE_CURRENT_SOURCE_DIR}/../../../build/cargo-target/${RUST_TARGET_TRIPLE}/release/libahsilence_dsp.a")
if(NOT EXISTS "${RUST_DSP_LIB}")
    message(FATAL_ERROR "Rust DSP library not found at ${RUST_DSP_LIB}. Run the Gradle compileRustDsp task first.")
endif()

add_library(ahsilence_dsp STATIC IMPORTED GLOBAL)
set_target_properties(ahsilence_dsp PROPERTIES IMPORTED_LOCATION "${RUST_DSP_LIB}")

add_library(ancengine SHARED
        audio/AncEngine.h
        audio/AncEngine.cpp
        dsp/rust_dsp.h
        jni/native_bridge.cpp
)

target_include_directories(ancengine PRIVATE ${CMAKE_CURRENT_SOURCE_DIR})

target_link_libraries(ancengine
        PRIVATE
        ahsilence_dsp
        oboe::oboe
        android
        log
        dl
        m
)
