# SPDX-License-Identifier: GPL-2.0-only
# wvrx-iq: one adapter's IQ on stdout, through wifi-sdr (GPL-2.0) and devourer. A separate process, so the
# decoders (MIT) only ever see a byte stream.
cmake_minimum_required(VERSION 3.21)
project(wvrx_iq CXX)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()

include(FetchContent)
set(WIFISDR_PATCH ${CMAKE_CURRENT_SOURCE_DIR}/../patches/wifi-sdr-macos.patch)
# Windows (MinGW) build fixes; guarded by _WIN32, so applied everywhere.
set(WIFISDR_WIN_PATCH ${CMAKE_CURRENT_SOURCE_DIR}/../patches/wifi-sdr-windows.patch)
FetchContent_Declare(wifisdr
  GIT_REPOSITORY https://github.com/snokvist/wifi-sdr
  GIT_TAG 66a78e56543633569caea665556f9d2d2685b482
  GIT_SUBMODULES external/devourer
)
FetchContent_GetProperties(wifisdr)
if(NOT wifisdr_POPULATED)
  FetchContent_Populate(wifisdr)
  # Patched on every configure from a clean checkout, so a changed patch replaces the old one rather than
  # failing to apply over it. FetchContent's PATCH_COMMAND runs only once per checkout.
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${WIFISDR_PATCH} ${WIFISDR_WIN_PATCH})
  execute_process(COMMAND git checkout -- . WORKING_DIRECTORY ${wifisdr_SOURCE_DIR} COMMAND_ERROR_IS_FATAL ANY)
  execute_process(COMMAND git apply ${WIFISDR_PATCH} WORKING_DIRECTORY ${wifisdr_SOURCE_DIR} COMMAND_ERROR_IS_FATAL ANY)
  execute_process(COMMAND git apply ${WIFISDR_WIN_PATCH} WORKING_DIRECTORY ${wifisdr_SOURCE_DIR} COMMAND_ERROR_IS_FATAL ANY)
  add_subdirectory(${wifisdr_SOURCE_DIR} ${wifisdr_BINARY_DIR} EXCLUDE_FROM_ALL)
endif()

find_package(Threads REQUIRED)
add_executable(wvrx-iq wvrx_iq.cpp)
target_link_libraries(wvrx-iq PRIVATE wsdrcore Threads::Threads)
if(WIN32)
  # One self-contained .exe: no libstdc++, winpthread or libusb DLLs to ship beside it.
  target_link_options(wvrx-iq PRIVATE -static)
endif()
target_compile_options(wvrx-iq PRIVATE -Wall -Wextra)

add_executable(loss-budget-test loss_budget_test.cpp)
target_link_libraries(loss-budget-test PRIVATE wsdrcore)
