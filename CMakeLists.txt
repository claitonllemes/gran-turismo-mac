cmake_minimum_required(VERSION 3.20)

set(CMAKE_OSX_ARCHITECTURES arm64 CACHE STRING "Só Apple Silicon")
set(CMAKE_OSX_DEPLOYMENT_TARGET 14.0 CACHE STRING "macOS mínimo do app")
project(gran-turismo-mac C CXX)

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
    runtime/src/gs/census.cpp
    runtime/src/gs/gif.cpp
    runtime/src/gs/queue.cpp
    runtime/src/gs/raster.cpp
    runtime/src/gs/record.cpp
    runtime/src/gs/diff.cpp
    runtime/src/gs/gpu/gpu.cpp
    runtime/src/gs/gpu/metalfx.mm
    runtime/src/gs/hw/proto.mm
    runtime/src/gs/hw/metal.mm
    runtime/src/gs/hw/draw.mm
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
# MetalFX is Objective-C only: this one file is Objective-C++ with ARC. It stays a CXX source so that
# enabling OBJCXX does not also change how SDL2 compiles its .m files.
set_source_files_properties(runtime/src/gs/gpu/metalfx.mm runtime/src/gs/hw/proto.mm runtime/src/gs/hw/metal.mm runtime/src/gs/hw/draw.mm PROPERTIES LANGUAGE CXX COMPILE_OPTIONS "-xobjective-c++;-fobjc-arc")
target_link_libraries(ps2runtime PUBLIC
    "${wgpu_native_SOURCE_DIR}/lib/libwgpu_native.a"
    "-framework Metal" "-framework MetalFX" "-framework QuartzCore" "-framework Foundation" "-framework CoreFoundation"
    "-framework IOKit" "-framework IOSurface" objc)

# SDL2 estático: o gt4-run não depende de nenhuma biblioteca fora do sistema
FetchContent_Declare(sdl2
    URL https://github.com/libsdl-org/SDL/releases/download/release-2.32.10/SDL2-2.32.10.tar.gz
    URL_HASH SHA256=5f5993c530f084535c65a6879e9b26ad441169b3e25d789d83287040a9ca5165
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE)
set(SDL_SHARED OFF CACHE BOOL "" FORCE)
set(SDL_STATIC ON CACHE BOOL "" FORCE)
set(SDL_TEST OFF CACHE BOOL "" FORCE)
set(SDL2_DISABLE_SDL2MAIN ON CACHE BOOL "" FORCE)
set(SDL2_DISABLE_INSTALL ON CACHE BOOL "" FORCE)
set(SDL2_DISABLE_UNINSTALL ON CACHE BOOL "" FORCE)

# Ninja: o prep compila o jogo com ele, também no Mac do jogador
FetchContent_Declare(ninja
    URL https://github.com/ninja-build/ninja/archive/refs/tags/v1.13.2.tar.gz
    URL_HASH SHA256=974d6b2f4eeefa25625d34da3cb36bdcebe7fbce40f4c16ac0835fd1c0cbae17
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE)
set(BUILD_TESTING OFF CACHE BOOL "" FORCE)
FetchContent_MakeAvailable(sdl2 ninja)

# Runner: janela SDL2 com uma CAMetalLayer, som e controle. O prep liga o
# gt4-run com ele, o runtime e o C++ gerado do jogo.
add_library(gt4runner STATIC runner/main.cpp runner/window.cpp runner/menu.cpp)
target_compile_options(gt4runner PRIVATE -Wall -Wextra)
target_link_libraries(gt4runner PRIVATE ps2runtime SDL2::SDL2-static)

# Ganchos nativos do GT4: funções C++ que o código traduzido chama no lugar
# de instruções do jogo (eerecomp --hooks gt4/hooks/<código do disco>.txt)
add_library(gt4hooks STATIC gt4/widescreen.cpp gt4/video.cpp)
target_include_directories(gt4hooks PUBLIC .)
target_compile_options(gt4hooks PRIVATE -Wall -Wextra)
target_link_libraries(gt4hooks PRIVATE ps2runtime)

# gs-replay: roda uma captura do GS (PS2_GS_RECORD, #66) sem o jogo
add_executable(gs-replay runtime/tools/gs_replay.cpp)
target_link_libraries(gs-replay PRIVATE ps2runtime)

# Kit do motor: o que o prep usa para traduzir e compilar o jogo, sem
# CMake nem Homebrew. `cmake --install <build> --component kit --prefix <kit>`
set(KIT COMPONENT kit)
install(TARGETS eerecomp vurecomp ninja RUNTIME DESTINATION bin ${KIT})
install(TARGETS ps2runtime gt4runner gt4hooks ARCHIVE DESTINATION lib ${KIT})
install(DIRECTORY gt4/hooks/ DESTINATION hooks ${KIT})
install(FILES "$<TARGET_FILE:SDL2::SDL2-static>" "${wgpu_native_SOURCE_DIR}/lib/libwgpu_native.a"
    DESTINATION lib ${KIT})
install(DIRECTORY runtime/include/ DESTINATION include ${KIT} FILES_MATCHING PATTERN "*.hpp")

# Licenças do que vai dentro do app
file(DOWNLOAD https://raw.githubusercontent.com/gfx-rs/wgpu-native/v29.0.1.1/LICENSE.MIT
    "${PROJECT_BINARY_DIR}/licenses/wgpu-native.txt"
    EXPECTED_HASH SHA256=c7fea58d1cfe49634cd92e54fc10a9d871f4b275321a4cd8c09e449122caaeb4)
install(FILES "${sdl2_SOURCE_DIR}/LICENSE.txt" DESTINATION licenses RENAME SDL2.txt ${KIT})
install(FILES "${ninja_SOURCE_DIR}/COPYING" DESTINATION licenses RENAME ninja.txt ${KIT})
install(FILES "${PROJECT_BINARY_DIR}/licenses/wgpu-native.txt" DESTINATION licenses ${KIT})
install(FILES LICENSE DESTINATION licenses RENAME gran-turismo-mac.txt ${KIT})
install(FILES runtime/src/ipu/NOTICE DESTINATION licenses RENAME play-ipu.txt ${KIT})
