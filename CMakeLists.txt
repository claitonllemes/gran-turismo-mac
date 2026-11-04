cmake_minimum_required(VERSION 3.20)

set(CMAKE_OSX_ARCHITECTURES arm64 CACHE STRING "Só Apple Silicon")
project(gran-turismo-mac CXX)

if(NOT APPLE OR NOT CMAKE_SYSTEM_PROCESSOR STREQUAL "arm64")
    message(FATAL_ERROR "Este projeto compila só no macOS com Apple Silicon (arm64).")
endif()

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_BUILD_TYPE)
    set(CMAKE_BUILD_TYPE Release)
endif()

# Recompilador: código do EE (R5900) para C++
add_executable(eerecomp
    recomp/main.cpp
    recomp/r5900.cpp
    recomp/elf.cpp
    recomp/analysis.cpp
    recomp/codegen.cpp)
target_compile_options(eerecomp PRIVATE -Wall -Wextra)

# Recompilador: microprogramas da VU1 para C++
add_executable(vurecomp recomp/vurecomp.cpp)
target_include_directories(vurecomp PRIVATE runtime/include)
target_compile_options(vurecomp PRIVATE -Wall -Wextra)

# wgpu-native: WebGPU sobre Metal, usado pelo GS
include(FetchContent)
FetchContent_Declare(wgpu_native
    URL https://github.com/gfx-rs/wgpu-native/releases/download/v29.0.1.1/wgpu-macos-aarch64-release.zip
    URL_HASH SHA256=a5797a37b1adf720bcd5dcffb291edbbd5b7b14be0a3874c28e6393a655a7a3e
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE)
FetchContent_MakeAvailable(wgpu_native)

# Shaders WGSL do GS, embutidos como strings
function(embed_shader source name)
    set(out "${PROJECT_BINARY_DIR}/${name}.cpp")
    add_custom_command(OUTPUT "${out}"
        COMMAND ${CMAKE_COMMAND} -DSRC=${PROJECT_SOURCE_DIR}/${source} -DOUT=${out} -DNAME=${name} -P ${PROJECT_SOURCE_DIR}/cmake/embed.cmake
        DEPENDS ${source} cmake/embed.cmake)
    target_sources(ps2runtime PRIVATE "${out}")
endfunction()

# Runtime: o PS2 simulado (tudo menos a CPU principal, que é recompilada)
add_library(ps2runtime STATIC
    runtime/src/memory.cpp
    runtime/src/dispatch.cpp
    runtime/src/system.cpp
    runtime/src/kernel.cpp
    runtime/src/hw.cpp
    runtime/src/cop.cpp
    runtime/src/disc.cpp
    runtime/src/dmac.cpp
    runtime/src/vif.cpp
    runtime/src/vu_micro.cpp
    runtime/src/ipu/ipu.cpp
    runtime/src/gs/gs.cpp
    runtime/src/gs/gif.cpp
    runtime/src/gs/queue.cpp
    runtime/src/gs/raster.cpp
    runtime/src/gs/gpu/gpu.cpp
    runtime/src/iop/cpu.cpp
    runtime/src/iop/kernel.cpp
    runtime/src/iop/libs.cpp
    runtime/src/iop/hw.cpp
    runtime/src/iop/spu2.cpp
    runtime/src/iop/sio2.cpp
    runtime/src/iop/io.cpp
    runtime/src/iop/cdvd.cpp
    runtime/src/iop/sif.cpp
    runtime/src/iop/cdvdfsv.cpp)
embed_shader(runtime/src/gs/gpu/gs.wgsl kGsShader)
embed_shader(runtime/src/gs/gpu/blit.wgsl kBlitShader)
target_include_directories(ps2runtime PUBLIC runtime/include PRIVATE "${wgpu_native_SOURCE_DIR}/include")
target_compile_options(ps2runtime PRIVATE -Wall -Wextra)
target_link_libraries(ps2runtime PUBLIC
    "${wgpu_native_SOURCE_DIR}/lib/libwgpu_native.a"
    "-framework Metal" "-framework QuartzCore" "-framework Foundation" "-framework CoreFoundation"
    "-framework IOKit" "-framework IOSurface" objc)

# Jogo e runner: só com o C++ gerado do GT4 (fica fora do git)
set(GT4_GENERATED "" CACHE PATH "Pasta com o C++ gerado pelo eerecomp e pelo vurecomp")
if(GT4_GENERATED)
    file(GLOB GT4_UNITS CONFIGURE_DEPENDS "${GT4_GENERATED}/*.cpp")
    add_library(gt4game STATIC ${GT4_UNITS})
    target_include_directories(gt4game PRIVATE "${GT4_GENERATED}")
    target_link_libraries(gt4game PUBLIC ps2runtime)
    target_compile_options(gt4game PRIVATE -Wno-unused-label -Wno-unused-variable)

    # gt4-run: janela SDL2 com uma CAMetalLayer, som e controle
    find_package(SDL2 REQUIRED)
    add_executable(gt4-run runner/main.cpp runner/window.cpp)
    target_compile_options(gt4-run PRIVATE -Wall -Wextra)
    target_link_libraries(gt4-run PRIVATE gt4game ps2runtime SDL2::SDL2
        "-framework Metal" "-framework QuartzCore")
endif()
