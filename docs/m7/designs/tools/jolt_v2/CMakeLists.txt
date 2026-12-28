cmake_minimum_required(VERSION 3.22)
project(SapphireJoltV2 LANGUAGES CXX)

# Mandatory D7 Sapphire determinism profile:
#   - JPH_DOUBLE_PRECISION=ON (f64 world coordinates)
#   - JPH_CROSS_PLATFORM_DETERMINISTIC=ON
#   - JPH_OBJECT_LAYER_BITS=64 (64-bit ObjectLayer)
#   - JPH_CACHE_LINE_SIZE=128 (Apple Silicon / M-series 128 B cache line)
#   - JPH_DEBUG_RENDERER=OFF (never drifts JPH_VERSION_ID)
#   - "SHELL:-ffp-model=precise -ffp-contract=off" (0 FMA; grouped so CMake never deduplicates)
#   - -fno-lto (prevents cross-language FFI inlining across Rust <-> C++)

if(NOT DEFINED JOLT_SOURCE)
    message(FATAL_ERROR "Pass -DJOLT_SOURCE=<path to upstream Jolt 5.7.0 tree>")
endif()

if(DEFINED JOLT_LIB AND EXISTS "${JOLT_LIB}")
    add_library(JoltStatic STATIC IMPORTED)
    set_target_properties(JoltStatic PROPERTIES
        IMPORTED_LOCATION "${JOLT_LIB}"
        INTERFACE_INCLUDE_DIRECTORIES "${JOLT_SOURCE}"
    )
    set(JOLT_TARGET JoltStatic)
else()
    set(DOUBLE_PRECISION ON CACHE BOOL "" FORCE)
    set(CROSS_PLATFORM_DETERMINISTIC ON CACHE BOOL "" FORCE)
    set(OBJECT_LAYER_BITS 64 CACHE STRING "" FORCE)
    set(USE_ASSERTS OFF CACHE BOOL "" FORCE)
    set(DEBUG_RENDERER_IN_DEBUG_AND_RELEASE OFF CACHE BOOL "" FORCE)
    set(PROFILER_IN_DEBUG_AND_RELEASE OFF CACHE BOOL "" FORCE)
    set(ENABLE_OBJECT_STREAM OFF CACHE BOOL "" FORCE)
    foreach(api CPU_COMPUTE MTL VK DX12)
        set(JPH_USE_${api} OFF CACHE BOOL "" FORCE)
    endforeach()
    set(INTERPROCEDURAL_OPTIMIZATION OFF CACHE BOOL "" FORCE)
    add_subdirectory("${JOLT_SOURCE}/Build" Jolt)
    target_compile_definitions(Jolt PUBLIC JPH_CACHE_LINE_SIZE=128)
    # Clang 21 warns that the second flag overrides part of the first, and Jolt builds with -Werror
    target_compile_options(Jolt PUBLIC "SHELL:-ffp-model=precise -ffp-contract=off" -Wno-unknown-warning-option -Wno-overriding-option)
    set(JOLT_TARGET Jolt)
endif()

# The four result patches of ../jolt/patches, on copies of their files. Their objects lie in the bridge, which is linked
# before Jolt, so the stock objects of the same files are not used. run_jolt_v2.py does the same without CMake.
set(PATCHED_DIR "${CMAKE_CURRENT_BINARY_DIR}/patched")
file(REMOVE_RECURSE "${PATCHED_DIR}")
set(PATCHED_SOURCES)
foreach(entry
    character-tie:Jolt/Physics/Character/CharacterVirtual.cpp
    query-bounds:Jolt/Physics/Collision/NarrowPhaseQuery.cpp
    wheel-tie:Jolt/Physics/Vehicle/VehicleCollisionTester.cpp
    ccd-tie:Jolt/Physics/PhysicsSystem.cpp
)
    string(REPLACE ":" ";" pair "${entry}")
    list(GET pair 0 name)
    list(GET pair 1 file)
    set(patch "${CMAKE_CURRENT_SOURCE_DIR}/../jolt/patches/${name}.patch")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${patch}" "${JOLT_SOURCE}/${file}")
    configure_file("${JOLT_SOURCE}/${file}" "${PATCHED_DIR}/${file}" COPYONLY)
    # Outside a repository, git apply works on plain files and refuses any fuzz
    execute_process(
        COMMAND "${CMAKE_COMMAND}" -E env "GIT_CEILING_DIRECTORIES=${CMAKE_CURRENT_BINARY_DIR}" git apply "${patch}"
        WORKING_DIRECTORY "${PATCHED_DIR}"
        RESULT_VARIABLE applied
    )
    if(NOT applied EQUAL 0)
        message(FATAL_ERROR "${name}.patch does not apply to ${JOLT_SOURCE}")
    endif()
    list(APPEND PATCHED_SOURCES "${PATCHED_DIR}/${file}")
endforeach()

add_library(jolt_v2_bridge STATIC
    jolt_v2_bench.cpp
    jolt_v2_rollback.cpp
    ${PATCHED_SOURCES}
)
target_include_directories(jolt_v2_bridge PUBLIC
    "${CMAKE_CURRENT_SOURCE_DIR}"
    "${JOLT_SOURCE}"
)
target_compile_definitions(jolt_v2_bridge PUBLIC
    JPH_CACHE_LINE_SIZE=128
    JPH_CROSS_PLATFORM_DETERMINISTIC
    JPH_DOUBLE_PRECISION
    JPH_OBJECT_LAYER_BITS=64
    NDEBUG
)
target_compile_features(jolt_v2_bridge PRIVATE cxx_std_17)
set_target_properties(jolt_v2_bridge PROPERTIES CXX_EXTENSIONS OFF)
target_compile_options(jolt_v2_bridge PRIVATE
    -O3
    -fno-exceptions
    -fno-rtti
    -fno-lto
    -faligned-allocation
    -pthread
    "SHELL:-ffp-model=precise -ffp-contract=off"
    -Wall
    -Wextra
    -Werror
    -Wno-unknown-warning-option
    -Wno-overriding-option
)
target_link_libraries(jolt_v2_bridge PUBLIC ${JOLT_TARGET})

add_executable(jolt_v2_points jolt_v2_points.cpp)
target_compile_features(jolt_v2_points PRIVATE cxx_std_17)
set_target_properties(jolt_v2_points PROPERTIES CXX_EXTENSIONS OFF)
target_compile_options(jolt_v2_points PRIVATE
    -O3
    -fno-exceptions
    -fno-rtti
    -fno-lto
    -faligned-allocation
    -pthread
    "SHELL:-ffp-model=precise -ffp-contract=off"
    -Wall
    -Wextra
    -Werror
    -Wno-unknown-warning-option
    -Wno-overriding-option
)
target_link_libraries(jolt_v2_points PRIVATE jolt_v2_bridge)
if(APPLE)
    target_link_libraries(jolt_v2_points PRIVATE "-framework Foundation")
endif()

# The rules that need no Jolt type, with their own check program. It uses no Jolt header, so it also
# builds without this file: clang++ -std=c++17 -O2 -ffp-contract=off jolt_v2_pure_check.cpp
enable_testing()
add_executable(jolt_v2_pure_check jolt_v2_pure_check.cpp)
target_compile_features(jolt_v2_pure_check PRIVATE cxx_std_17)
set_target_properties(jolt_v2_pure_check PROPERTIES CXX_EXTENSIONS OFF)
target_compile_options(jolt_v2_pure_check PRIVATE
    -O2
    -pthread
    "SHELL:-ffp-model=precise -ffp-contract=off"
    -Wall
    -Wextra
    -Werror
    -Wno-unknown-warning-option
    -Wno-overriding-option
)
add_test(NAME jolt_v2_pure_check COMMAND jolt_v2_pure_check)
