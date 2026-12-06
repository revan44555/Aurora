cmake_minimum_required(VERSION 3.18.1)
project("androidx.graphics.path")

set(VERSION_SCRIPT "${CMAKE_CURRENT_SOURCE_DIR}/libandroidx.graphics.path.map")

add_library(
    androidx.graphics.path
    SHARED
    Conic.cpp
    PathIterator.cpp
    pathway.cpp
)

set_target_properties(
    androidx.graphics.path
    PROPERTIES
    CXX_STANDARD 17
    CXX_STANDARD_REQUIRED ON
    LIBRARY_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}"
)

target_compile_options(
    androidx.graphics.path
    PRIVATE
    -O3
    -Wno-unused-command-line-argument
    -fno-exceptions
    -fno-unwind-tables
    -fno-asynchronous-unwind-tables
    -fno-rtti
    -ffast-math
    -ffp-contract=fast
    -fvisibility-inlines-hidden
    -fvisibility=hidden
    -fomit-frame-pointer
    -ffunction-sections
    -fdata-sections
)

find_library(ANDROID_LIBRARY android REQUIRED)
target_link_libraries(androidx.graphics.path PRIVATE ${ANDROID_LIBRARY})

target_link_options(
    androidx.graphics.path
    PRIVATE
    "-Wl,--hash-style=both"
    "-Wl,-Bsymbolic-functions"
    "-Wl,--gc-sections"
    "-Wl,--version-script=${VERSION_SCRIPT}"
    "-Wl,-z,max-page-size=16384"
    "-Wl,-z,common-page-size=16384"
    "-nostdlib++"
)
