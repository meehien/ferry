# Ferry's Qt front end: the Qt Widgets application, linked with the Rust half
# (crates/ferry-qt, a static library built by cargo).
#   cmake -S crates/ferry-qt/cpp -B build-qt -G Ninja -DCMAKE_BUILD_TYPE=Release
#   cmake --build build-qt          # → build-qt/ferry-qt
cmake_minimum_required(VERSION 3.21)
project(ferry-qt LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.5 REQUIRED COMPONENTS Widgets DBus)

# The cargo workspace is three levels up; its target directory can be moved
# with CARGO_TARGET_DIR, as cargo allows.
get_filename_component(FERRY_WORKSPACE "${CMAKE_CURRENT_SOURCE_DIR}/../../.." ABSOLUTE)
if(DEFINED ENV{CARGO_TARGET_DIR})
    # Relative: to the workspace, where cargo runs.
    get_filename_component(FERRY_TARGET_DIR "$ENV{CARGO_TARGET_DIR}" ABSOLUTE BASE_DIR "${FERRY_WORKSPACE}")
else()
    set(FERRY_TARGET_DIR "${FERRY_WORKSPACE}/target")
endif()
set(FERRY_RUST_LIB "${FERRY_TARGET_DIR}/release/libferry_qt.a")

# Always run cargo: it knows when nothing changed. Packagers pass e.g.
# -DFERRY_CARGO_ARGS=--frozen.
set(FERRY_CARGO_ARGS "" CACHE STRING "Extra arguments for cargo build")
separate_arguments(FERRY_CARGO_ARGS_LIST UNIX_COMMAND "${FERRY_CARGO_ARGS}")
add_custom_target(ferry_rust
    COMMAND cargo build --release ${FERRY_CARGO_ARGS_LIST} -p ferry-qt
    WORKING_DIRECTORY "${FERRY_WORKSPACE}"
    BYPRODUCTS "${FERRY_RUST_LIB}"
    USES_TERMINAL)

add_executable(ferry-qt main.cpp appservice.cpp hub.cpp dialogs.cpp keyswindow.cpp syncdialog.cpp mainwindow.cpp pane.cpp tabview.cpp filemodel.cpp prompts.cpp keyring.cpp transfers.cpp sidebar.cpp quickopen.cpp settingsdialog.cpp toolbar.cpp style.cpp)
add_dependencies(ferry-qt ferry_rust)
target_link_libraries(ferry-qt PRIVATE Qt6::Widgets Qt6::DBus "${FERRY_RUST_LIB}" pthread dl m)

install(TARGETS ferry-qt RUNTIME DESTINATION bin)
