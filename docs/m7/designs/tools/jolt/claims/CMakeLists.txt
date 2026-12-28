# Builds the claim programs against an unpacked Jolt in the D7 profile. See check.py.
cmake_minimum_required(VERSION 3.22)
project(JoltClaims LANGUAGES CXX)
add_subdirectory("${JOLT_SOURCE}/Build" Jolt)
target_compile_definitions(Jolt PUBLIC JPH_CACHE_LINE_SIZE=128)
target_compile_options(Jolt PUBLIC "SHELL:-ffp-model=precise -ffp-contract=off" -Wno-unknown-warning-option -Wno-overriding-option)
foreach(name ${PROGRAMS})
    add_executable(${name} ${name}.cpp)
    target_link_libraries(${name} PRIVATE Jolt)
    target_compile_features(${name} PRIVATE cxx_std_17)
    # The programs read private sizes and members
    target_compile_options(${name} PRIVATE -Wall -Werror -fno-exceptions -fno-rtti -fno-access-control)
    set_target_properties(${name} PROPERTIES CXX_EXTENSIONS OFF)
endforeach()
