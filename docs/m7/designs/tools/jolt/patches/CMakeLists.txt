# Kit prototype: builds a patched copy of Jolt with the programs in PROGRAMS. See check.py.
cmake_minimum_required(VERSION 3.22)
project(JoltPatches LANGUAGES CXX)
add_subdirectory("${JOLT_SOURCE}/Build" Jolt)
target_compile_definitions(Jolt PUBLIC JPH_CACHE_LINE_SIZE=128 ${JOLT_DEFINES})
# Clang 21 warns that the second flag overrides part of the first, and Jolt builds with -Werror
target_compile_options(Jolt PUBLIC "SHELL:-ffp-model=precise -ffp-contract=off" -Wno-unknown-warning-option -Wno-overriding-option ${JOLT_FLAGS})
if(JOLT_LINK_FLAGS)
    target_link_options(Jolt PUBLIC ${JOLT_LINK_FLAGS})
endif()
# These tests call private parts of CharacterVirtual
set_source_files_properties(character_test.cpp character_tie_test.cpp PROPERTIES COMPILE_OPTIONS -fno-access-control)
foreach(name ${PROGRAMS})
    add_executable(${name} ${name}.cpp)
    target_link_libraries(${name} PRIVATE Jolt)
    target_compile_features(${name} PRIVATE cxx_std_17)
    target_compile_options(${name} PRIVATE -Wall -Werror -fno-exceptions -fno-rtti)
    set_target_properties(${name} PROPERTIES CXX_EXTENSIONS OFF)
endforeach()
