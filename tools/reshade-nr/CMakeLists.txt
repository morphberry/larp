cmake_minimum_required(VERSION 3.24)
project(larp_reshade_nr LANGUAGES CXX)

if(NOT WIN32 OR NOT CMAKE_SIZEOF_VOID_P EQUAL 8)
    message(FATAL_ERROR "The add-on requires a 64-bit Windows target.")
endif()

set(RESHADE_INCLUDE "" CACHE PATH "Path to the ReShade add-on SDK include directory")
if(NOT EXISTS "${RESHADE_INCLUDE}/reshade.hpp")
    message(FATAL_ERROR "Supply -DRESHADE_INCLUDE=<ReShade SDK include directory>.")
endif()

add_library(larp-dlss-nr SHARED larp_nr.cpp)
target_compile_features(larp-dlss-nr PRIVATE cxx_std_17)
target_compile_definitions(larp-dlss-nr PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX)
target_include_directories(larp-dlss-nr SYSTEM PRIVATE "${RESHADE_INCLUDE}")
set_target_properties(larp-dlss-nr PROPERTIES
    PREFIX ""
    SUFFIX ".addon64"
    MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>"
)
