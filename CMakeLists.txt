cmake_minimum_required(VERSION 3.20)

set(CMAKE_OSX_ARCHITECTURES arm64 CACHE STRING "Apple Silicon only")
set(CMAKE_OSX_DEPLOYMENT_TARGET 14.0 CACHE STRING "Minimum macOS for the app")
project(gran-turismo-mac C CXX)

if(NOT APPLE OR NOT CMAKE_SYSTEM_PROCESSOR STREQUAL "arm64")
    message(FATAL_ERROR "This project builds only on macOS with Apple Silicon (arm64).")
endif()

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_BUILD_TYPE)
    set(CMAKE_BUILD_TYPE Release)
endif()

# Recompiler: EE (R5900) code to C++
add_executable(eerecomp
    recomp/main.cpp
    recomp/r5900.cpp
    recomp/elf.cpp
    recomp/analysis.cpp
    recomp/codegen.cpp)
target_compile_options(eerecomp PRIVATE -Wall -Wextra)

# Recompiler: VU1 microprograms to C++
add_executable(vurecomp recomp/vurecomp.cpp)
target_include_directories(vurecomp PRIVATE runtime/include)
target_compile_options(vurecomp PRIVATE -Wall -Wextra)

include(FetchContent)

# Runtime: the simulated PS2 (everything except the main CPU, which is recompiled)
add_library(ps2runtime STATIC
    runtime/src/memory.cpp
    runtime/src/dispatch.cpp
    runtime/src/system.cpp
    runtime/src/color_lut.cpp
    runtime/src/kernel.cpp
    runtime/src/hw.cpp
    runtime/src/cop.cpp
    runtime/src/disc.cpp
    runtime/src/dmac.cpp
    runtime/src/vif.cpp
    runtime/src/vu_micro.cpp
    runtime/src/ipu/ipu.cpp
    runtime/src/gs/gs.cpp
    runtime/src/gs/transfer.cpp
    runtime/src/gs/capture.cpp
    runtime/src/gs/display.cpp
    runtime/src/gs/movie.cpp
    runtime/src/gs/census.cpp
    runtime/src/gs/gif.cpp
    runtime/src/gs/queue.cpp
    runtime/src/gs/raster.cpp
    runtime/src/gs/record.cpp
    runtime/src/gs/diff.cpp
    runtime/src/gs/hw/proto.mm
    runtime/src/gs/hw/proto_record.mm
    runtime/src/gs/hw/proto_shader.mm
    runtime/src/gs/hw/proto_pipelines.mm
    runtime/src/gs/hw/proto_schedule.mm
    runtime/src/gs/hw/proto_encode.mm
    runtime/src/gs/hw/metal.mm
    runtime/src/gs/hw/draw.mm
    runtime/src/gs/hw/draw_batch.mm
    runtime/src/gs/hw/draw_prim.mm
    runtime/src/gs/hw/draw_atlas.mm
    runtime/src/gs/hw/draw_frame.mm
    runtime/src/gs/hw/draw_pipelines.mm
    runtime/src/gs/hw/draw_shaders.mm
    runtime/src/gs/hw/draw_targets.mm
    runtime/src/gs/hw/draw_textures.mm
    runtime/src/gs/hw/draw_clut.mm
    runtime/src/gs/hw/draw_texdump.mm
    runtime/src/gs/hw/draw_flares.mm
    runtime/src/gs/hw/draw_tone.mm
    runtime/src/gs/hw/draw_accum.mm
    runtime/src/gs/hw/replace.mm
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
target_include_directories(ps2runtime PUBLIC runtime/include)
target_compile_options(ps2runtime PRIVATE -Wall -Wextra)
# Metal and MetalFX are Objective-C only: the hardware renderer's files are Objective-C++ with ARC. They stay CXX
# sources so that enabling OBJCXX does not also change how SDL2 compiles its .m files.
set_source_files_properties(runtime/src/gs/hw/proto.mm runtime/src/gs/hw/proto_record.mm runtime/src/gs/hw/proto_shader.mm runtime/src/gs/hw/proto_pipelines.mm runtime/src/gs/hw/proto_schedule.mm runtime/src/gs/hw/proto_encode.mm runtime/src/gs/hw/metal.mm runtime/src/gs/hw/draw.mm runtime/src/gs/hw/draw_batch.mm runtime/src/gs/hw/draw_prim.mm runtime/src/gs/hw/draw_atlas.mm runtime/src/gs/hw/draw_frame.mm runtime/src/gs/hw/draw_pipelines.mm runtime/src/gs/hw/draw_shaders.mm runtime/src/gs/hw/draw_targets.mm runtime/src/gs/hw/draw_textures.mm runtime/src/gs/hw/draw_clut.mm runtime/src/gs/hw/draw_texdump.mm runtime/src/gs/hw/draw_flares.mm runtime/src/gs/hw/draw_tone.mm runtime/src/gs/hw/draw_accum.mm runtime/src/gs/hw/replace.mm PROPERTIES LANGUAGE CXX COMPILE_OPTIONS "-xobjective-c++;-fobjc-arc")
# PGO (#369): the runtime is laid out by a profile of real races (docs/building.md, "The runtime's profile"). It never decides whether the build works:
# no file, or one this compiler cannot read (tried here), builds without it, and a function that changed since is compiled as if it had no profile.
# Names of static functions carry the file's name without its folder, so the profile matches a checkout anywhere.
option(GT4_PGO_GENERATE "Instrument the runtime to collect a new profile (tools/pgo.sh)" OFF)
set(PGO_PROFILE "${CMAKE_CURRENT_SOURCE_DIR}/runtime/pgo/ps2runtime.profdata")
set(PGO_NAMES "SHELL:-mllvm -static-func-full-module-prefix=false")
file(GLOB PGO_FOUND CONFIGURE_DEPENDS "${PGO_PROFILE}")  # configures again when the file appears or goes
if(GT4_PGO_GENERATE)
    target_compile_options(ps2runtime PRIVATE -fprofile-generate -fprofile-update=atomic "${PGO_NAMES}")
elseif(PGO_FOUND)
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${PGO_PROFILE}")
    execute_process(COMMAND "${CMAKE_CXX_COMPILER}" "-fprofile-use=${PGO_PROFILE}" -mllvm -static-func-full-module-prefix=false -O1 -x c++ -c /dev/null -o "${CMAKE_CURRENT_BINARY_DIR}/pgo-try.o"
        RESULT_VARIABLE PGO_TRIED OUTPUT_QUIET ERROR_QUIET)
    if(PGO_TRIED EQUAL 0)
        target_compile_options(ps2runtime PRIVATE "-fprofile-use=${PGO_PROFILE}" "${PGO_NAMES}" -Wno-profile-instr-out-of-date -Wno-profile-instr-unprofiled -Wno-backend-plugin)
        get_target_property(PGO_SOURCES ps2runtime SOURCES)
        set_property(SOURCE ${PGO_SOURCES} APPEND PROPERTY OBJECT_DEPENDS "${PGO_PROFILE}")
    else()
        message(STATUS "The runtime's profile cannot be read by this compiler: built without it")
    endif()
endif()
target_link_libraries(ps2runtime PUBLIC
    "-framework Metal" "-framework MetalFX" "-framework QuartzCore" "-framework Foundation" "-framework AppKit" "-framework CoreFoundation"
    "-framework IOKit" "-framework IOSurface" "-framework ImageIO" "-framework CoreGraphics" objc)

# Static SDL2: gt4-run depends on no library outside the system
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

# Ninja: prep builds the game with it, also on the player's Mac
FetchContent_Declare(ninja
    URL https://github.com/ninja-build/ninja/archive/refs/tags/v1.13.2.tar.gz
    URL_HASH SHA256=974d6b2f4eeefa25625d34da3cb36bdcebe7fbce40f4c16ac0835fd1c0cbae17
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE)
set(BUILD_TESTING OFF CACHE BOOL "" FORCE)
FetchContent_MakeAvailable(sdl2 ninja)

# Runner: SDL2 window with a CAMetalLayer, sound and controller. prep links
# gt4-run with it, the runtime and the game's generated C++.
# The achievements' badges (#377) are compiled in too: a table of their files, one #embed each.
file(GLOB GT4_BADGES CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/badges/earned/*.svg")
set(badge_data "#include \"badges.hpp\"\n#pragma clang diagnostic ignored \"-Wc23-extensions\"\nnamespace menu::badges {\n")
set(badge_rows "")
set(badge_count 0)
foreach(svg IN LISTS GT4_BADGES)
    get_filename_component(id "${svg}" NAME_WE)
    string(APPEND badge_data "static constexpr char k${badge_count}[] = {\n#embed \"${svg}\"\n};\n")
    string(APPEND badge_rows "    {\"${id}\", {k${badge_count}, sizeof k${badge_count}}},\n")
    math(EXPR badge_count "${badge_count} + 1")
endforeach()
file(CONFIGURE OUTPUT "${CMAKE_CURRENT_BINARY_DIR}/badge_files.cpp" CONTENT "${badge_data}const File kFiles[] = {\n${badge_rows}};\nconst unsigned kFileCount = ${badge_count};\n}\n" @ONLY)
set_source_files_properties("${CMAKE_CURRENT_BINARY_DIR}/badge_files.cpp" PROPERTIES OBJECT_DEPENDS "${GT4_BADGES}")
add_library(gt4runner STATIC runner/main.cpp runner/window.cpp runner/menu.cpp runner/menu_draw.cpp runner/options.cpp runner/home_button.mm
    runner/achievements.cpp runner/badges.cpp runner/chime.cpp "${CMAKE_CURRENT_BINARY_DIR}/badge_files.cpp")
# The achievements' list and notices come from the game's hooks (gt4/achievements/notices.hpp).
target_include_directories(gt4runner PRIVATE . runner)
set_source_files_properties(runner/home_button.mm PROPERTIES LANGUAGE CXX COMPILE_OPTIONS "-xobjective-c++;-fobjc-arc")
target_compile_options(gt4runner PRIVATE -Wall -Wextra)
target_link_libraries(gt4runner PRIVATE ps2runtime SDL2::SDL2-static "-framework CoreText" "-framework CoreGraphics")

# Native GT4 hooks: C++ functions that the translated code calls in place
# of game instructions (eerecomp --hooks gt4/hooks/<disc code>.txt)
add_library(gt4hooks STATIC gt4/widescreen.cpp gt4/video.cpp gt4/license.cpp gt4/pedals.cpp gt4/fov.cpp gt4/camera.cpp gt4/aspect.cpp gt4/wind.cpp gt4/courses.cpp gt4/intro.cpp gt4/car_data.cpp gt4/race_length.cpp gt4/event_rules.cpp gt4/menu_script.cpp gt4/event_garage.cpp gt4/owned_cars.cpp gt4/car_care.cpp gt4/aids.cpp gt4/flares.cpp gt4/game_options.cpp gt4/race_hud.cpp gt4/lap_gap.cpp gt4/speed_tests.cpp
    gt4/achievements/catalogue.cpp gt4/achievements/disc_tables.cpp gt4/achievements/edits.cpp gt4/achievements/evaluate.cpp
    gt4/achievements/hooks.cpp gt4/achievements/kept.cpp gt4/achievements/notices.cpp)
# The achievements' catalogue is compiled in (#390).
set(GT4_CATALOGUE "${CMAKE_CURRENT_SOURCE_DIR}/gt4/achievements/catalogue.txt")
set_source_files_properties(gt4/achievements/catalogue.cpp PROPERTIES COMPILE_DEFINITIONS "GT4_CATALOGUE=\"${GT4_CATALOGUE}\"" OBJECT_DEPENDS "${GT4_CATALOGUE}")
target_include_directories(gt4hooks PUBLIC .)
target_compile_options(gt4hooks PRIVATE -Wall -Wextra)
target_link_libraries(gt4hooks PRIVATE ps2runtime)

# gs-replay: runs a GS capture (PS2_GS_RECORD, #66) without the game
add_executable(gs-replay runtime/tools/gs_replay.cpp)
target_link_libraries(gs-replay PRIVATE ps2runtime)

# replace-check: the texture replacement loader's hash and manifest reader (#240), and a folder `prep fonts` wrote
add_executable(replace-check runtime/tools/replace_check.cpp)
target_link_libraries(replace-check PRIVATE ps2runtime)

# transfer-check: host-to-local uploads write the same GS memory as one write_pixel per pixel (#325)
add_executable(transfer-check runtime/tools/transfer_check.cpp)
target_link_libraries(transfer-check PRIVATE ps2runtime)
target_include_directories(transfer-check PRIVATE runtime/src)

# vertex-check: a strip's vertex loops decoded at once leave the same state and draw the same triangles as one register write at a time (#360)
add_executable(vertex-check runtime/tools/vertex_check.cpp)
target_link_libraries(vertex-check PRIVATE ps2runtime)
target_include_directories(vertex-check PRIVATE runtime/src)

# kick-check: an XGKICK posts its packet as one message, also when it wraps VU memory (#368)
add_executable(kick-check runtime/tools/kick_check.cpp)
target_link_libraries(kick-check PRIVATE ps2runtime)
target_include_directories(kick-check PRIVATE runtime/src)

# lut-check: the window pass's colour LUT (#246), saturation (#253) and effects (#252) on dumped frames, and the generated test LUTs
add_executable(lut-check runtime/tools/lut_check.cpp)
target_link_libraries(lut-check PRIVATE ps2runtime)

# achievements-check: the achievements' conditions on a made-up career, or on the one in a save state (#390), and the file of what was earned (#376)
add_executable(achievements-check gt4/achievements/check.cpp)
target_link_libraries(achievements-check PRIVATE gt4hooks ps2runtime)

# speed-tests-check: the speed recorded in a Power & Speed test and its file, on made-up runs
add_executable(speed-tests-check gt4/speed_tests_check.cpp)
target_link_libraries(speed-tests-check PRIVATE gt4hooks ps2runtime)

# options-check: the player's options file is read and written as the menu and the launcher expect (#415)
add_executable(options-check runner/options_check.cpp runner/options.cpp)
target_include_directories(options-check PRIVATE runtime/include)

# Engine kit: what prep uses to translate and build the game, without
# CMake or Homebrew. `cmake --install <build> --component kit --prefix <kit>`
set(KIT COMPONENT kit)
install(TARGETS eerecomp vurecomp ninja RUNTIME DESTINATION bin ${KIT})
install(TARGETS ps2runtime gt4runner gt4hooks ARCHIVE DESTINATION lib ${KIT})
install(DIRECTORY gt4/hooks/ DESTINATION hooks ${KIT})
install(FILES "$<TARGET_FILE:SDL2::SDL2-static>" DESTINATION lib ${KIT})
install(DIRECTORY runtime/include/ DESTINATION include ${KIT} FILES_MATCHING PATTERN "*.hpp")

# Licenses for what goes inside the app
install(FILES "${sdl2_SOURCE_DIR}/LICENSE.txt" DESTINATION licenses RENAME SDL2.txt ${KIT})
install(FILES "${ninja_SOURCE_DIR}/COPYING" DESTINATION licenses RENAME ninja.txt ${KIT})
install(FILES LICENSE DESTINATION licenses RENAME gran-turismo-mac.txt ${KIT})
install(FILES runtime/src/ipu/NOTICE DESTINATION licenses RENAME play-ipu.txt ${KIT})
