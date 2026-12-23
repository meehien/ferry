# ShellShip's Qt front end: the Qt Widgets application, linked with the Rust half
# (crates/shellship-qt, a static library built by cargo).
#   cmake -S crates/shellship-qt/cpp -B build-qt -G Ninja -DCMAKE_BUILD_TYPE=Release
#   cmake --build build-qt          # → build-qt/shellship-qt
cmake_minimum_required(VERSION 3.21)
project(shellship-qt LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.5 REQUIRED COMPONENTS Widgets DBus Svg)

# The cargo workspace is three levels up; its target directory can be moved
# with CARGO_TARGET_DIR, as cargo allows.
get_filename_component(SHELLSHIP_WORKSPACE "${CMAKE_CURRENT_SOURCE_DIR}/../../.." ABSOLUTE)
if(DEFINED ENV{CARGO_TARGET_DIR})
    # Relative: to the workspace, where cargo runs.
    get_filename_component(SHELLSHIP_TARGET_DIR "$ENV{CARGO_TARGET_DIR}" ABSOLUTE BASE_DIR "${SHELLSHIP_WORKSPACE}")
else()
    set(SHELLSHIP_TARGET_DIR "${SHELLSHIP_WORKSPACE}/target")
endif()
set(SHELLSHIP_RUST_LIB "${SHELLSHIP_TARGET_DIR}/release/libshellship_qt.a")

# Always run cargo: it knows when nothing changed. Packagers pass e.g.
# -DSHELLSHIP_CARGO_ARGS=--frozen.
set(SHELLSHIP_CARGO_ARGS "" CACHE STRING "Extra arguments for cargo build")
separate_arguments(SHELLSHIP_CARGO_ARGS_LIST UNIX_COMMAND "${SHELLSHIP_CARGO_ARGS}")
add_custom_target(shellship_rust
    COMMAND cargo build --release ${SHELLSHIP_CARGO_ARGS_LIST} -p shellship-qt
    WORKING_DIRECTORY "${SHELLSHIP_WORKSPACE}"
    BYPRODUCTS "${SHELLSHIP_RUST_LIB}"
    USES_TERMINAL)

add_executable(shellship-qt main.cpp appservice.cpp hub.cpp dialogs.cpp keyswindow.cpp mainwindow.cpp windowtop.cpp messagebox.cpp commands.cpp logwindow.cpp checksums.cpp toolwindow.cpp afterwards.cpp pane.cpp tabview.cpp filemodel.cpp prompts.cpp keyring.cpp transfers.cpp sidebar.cpp favoritesmenu.cpp quickopen.cpp settingsdialog.cpp optionrow.cpp connectionwindow.cpp toolbar.cpp viewoptions.cpp style.cpp look.cpp layout.cpp)
# Its own icon, for a program that is not installed.
qt_add_resources(shellship-qt icon PREFIX "/" BASE "${SHELLSHIP_WORKSPACE}/packaging/icons" FILES "${SHELLSHIP_WORKSPACE}/packaging/icons/io.github.meehien.ShellShip.svg")
add_dependencies(shellship-qt shellship_rust)
target_link_libraries(shellship-qt PRIVATE Qt6::Widgets Qt6::DBus Qt6::Svg "${SHELLSHIP_RUST_LIB}" pthread dl m)

install(TARGETS shellship-qt RUNTIME DESTINATION bin)
