# Stands where the NDK's toolchain file is for llama.cpp's build (llama-cpp-sys-4 reads
# $ANDROID_NDK/build/cmake/android.toolchain.cmake). It is the NDK's own file, plus one
# change: llama-cpp-sys-4 compiles for -march=armv8.7a (it passes
# -DCMAKE_C_FLAGS=-march=armv8.7a), which uses instructions many phones in use do not
# have (i8mm on Cortex-A76/A78/A55), and the app would be killed the moment a model
# starts. A toolchain file runs after the command line's cache entries are made, so the
# flags are replaced here, in the cache, and ggml's own -march is pinned to the same.
#
# AXON_REAL_NDK: the NDK itself.
if(NOT DEFINED ENV{AXON_REAL_NDK})
  message(FATAL_ERROR "AXON_REAL_NDK must name the Android NDK")
endif()
include("$ENV{AXON_REAL_NDK}/build/cmake/android.toolchain.cmake")
# Cortex-A55/A75 and later: phones from 2018 on. The engine checks for dotprod before it
# loads a model (plugins/models-local/src/llama.rs).
set(AXON_ARM_ARCH "armv8.2-a+dotprod")
set(CMAKE_C_FLAGS "-march=${AXON_ARM_ARCH}" CACHE STRING "C flags (Axon: phones in use)" FORCE)
set(CMAKE_CXX_FLAGS "-march=${AXON_ARM_ARCH}" CACHE STRING "C++ flags (Axon: phones in use)" FORCE)
set(GGML_CPU_ARM_ARCH "${AXON_ARM_ARCH}" CACHE STRING "ggml CPU arch (Axon: phones in use)" FORCE)
