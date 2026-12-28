cmake_minimum_required(VERSION 3.22)
project(LuauTypeProbe LANGUAGES CXX)
find_package(Git REQUIRED)
find_package(Python3 3.9 REQUIRED COMPONENTS Interpreter)
set(LUAU_SOURCE "" CACHE PATH "Local clean Luau 0.740 checkout")
set(pin c0e346edd89066b44dca174c9f54ce84c746a540)
if(NOT EXISTS "${LUAU_SOURCE}/.git")
    message(FATAL_ERROR "Set LUAU_SOURCE to a local Git checkout of Luau at ${pin}")
endif()
function(git_read result)
    execute_process(COMMAND "${GIT_EXECUTABLE}" -C "${LUAU_SOURCE}" ${ARGN}
        COMMAND_ERROR_IS_FATAL ANY OUTPUT_VARIABLE value OUTPUT_STRIP_TRAILING_WHITESPACE)
    set("${result}" "${value}" PARENT_SCOPE)
endfunction()
git_read(head rev-parse HEAD)
git_read(changes status --porcelain --untracked-files=all)
if(NOT head STREQUAL pin OR NOT changes STREQUAL "")
    message(FATAL_ERROR "Expected clean Luau checkout at ${pin}")
endif()

set(LUAU_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LUAU_BUILD_CLI OFF CACHE BOOL "" FORCE)
add_subdirectory("${LUAU_SOURCE}" luau EXCLUDE_FROM_ALL)
add_executable(type_probe frontend.cpp)
target_link_libraries(type_probe PRIVATE Luau.Analysis Luau.CLI.lib)
target_compile_definitions(type_probe PRIVATE PROBE_DIR="${CMAKE_CURRENT_SOURCE_DIR}")

enable_testing()
add_test(NAME strict_examples COMMAND "${Python3_EXECUTABLE}" -B
    "${CMAKE_CURRENT_SOURCE_DIR}/controls.py" "$<TARGET_FILE:type_probe>")

# Optional. No timing thresholds in CTest.
add_executable(type_cost EXCLUDE_FROM_ALL cost.cpp)
target_link_libraries(type_cost PRIVATE Luau.Analysis Luau.CLI.lib)
