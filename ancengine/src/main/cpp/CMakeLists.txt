cmake_minimum_required(VERSION 3.22.1)

project("ancengine" LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(CMAKE_CXX_FLAGS_RELEASE "${CMAKE_CXX_FLAGS_RELEASE} -O3 -fno-math-errno")

find_package(oboe REQUIRED CONFIG)

set(RUST_DSP_LIB "${CMAKE_CURRENT_SOURCE_DIR}/../../../build/rustJniLibs/${ANDROID_ABI}/libahsilence_dsp.a")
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
