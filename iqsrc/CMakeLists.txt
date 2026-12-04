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
FetchContent_Declare(wifisdr
  GIT_REPOSITORY https://github.com/snokvist/wifi-sdr
  GIT_TAG 66a78e56543633569caea665556f9d2d2685b482
  GIT_SUBMODULES external/devourer
  # recording.cpp's flush-behind is Linux-only; wvrx-iq never records
  PATCH_COMMAND sh -c "git apply --reverse --check ${CMAKE_CURRENT_SOURCE_DIR}/../patches/wifi-sdr-macos.patch 2>/dev/null || git apply ${CMAKE_CURRENT_SOURCE_DIR}/../patches/wifi-sdr-macos.patch")
FetchContent_GetProperties(wifisdr)
if(NOT wifisdr_POPULATED)
  FetchContent_Populate(wifisdr)
  add_subdirectory(${wifisdr_SOURCE_DIR} ${wifisdr_BINARY_DIR} EXCLUDE_FROM_ALL)
endif()

find_package(Threads REQUIRED)
add_executable(wvrx-iq wvrx_iq.cpp)
target_link_libraries(wvrx-iq PRIVATE wsdrcore Threads::Threads)
target_compile_options(wvrx-iq PRIVATE -Wall -Wextra)
