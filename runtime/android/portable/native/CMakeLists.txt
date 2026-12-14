cmake_minimum_required(VERSION 3.22.1)
project(nexa_portable_bindings LANGUAGES CXX)

if(NOT DEFINED NEXA_RUNTIME_FFI_INCLUDE)
    message(FATAL_ERROR "Set NEXA_RUNTIME_FFI_INCLUDE to crates/nexa-runtime-ffi/include")
endif()
if(NOT DEFINED NEXA_RUNTIME_FFI_LIB)
    message(FATAL_ERROR "Set NEXA_RUNTIME_FFI_LIB to the ABI-specific Rust static library")
endif()

add_library(nexa_runtime_ffi STATIC IMPORTED)
set_target_properties(nexa_runtime_ffi PROPERTIES IMPORTED_LOCATION "${NEXA_RUNTIME_FFI_LIB}")

add_library(nexa_portable_bindings SHARED
    NexaPortableBindingsJni.cpp
    NexaPortableUpdateStoreJni.cpp
)
target_compile_features(nexa_portable_bindings PRIVATE cxx_std_17)
target_compile_definitions(nexa_portable_bindings PRIVATE NEXA_ENABLE_OTA_STORE=1)
target_include_directories(nexa_portable_bindings PRIVATE "${NEXA_RUNTIME_FFI_INCLUDE}")
target_compile_options(nexa_portable_bindings PRIVATE -Wall -Wextra -Werror)
target_link_libraries(nexa_portable_bindings PRIVATE nexa_runtime_ffi log android)
