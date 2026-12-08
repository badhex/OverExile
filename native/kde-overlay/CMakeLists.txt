cmake_minimum_required(VERSION 3.21)
project(overexile_kde_host LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)

find_package(Qt6 6.8 REQUIRED COMPONENTS Core Gui DBus Qml Quick WebEngineQuick WebChannel)
find_package(LayerShellQt 6.6 REQUIRED)
find_package(KF6GlobalAccel 6.0 REQUIRED)

add_executable(overexile-kde-host main.cpp kwin_focus_guard.cpp kwin_focus_guard.h browser.qrc)
target_link_libraries(overexile-kde-host PRIVATE
    Qt6::Core Qt6::Gui Qt6::DBus Qt6::Qml Qt6::Quick Qt6::WebEngineQuick Qt6::WebChannel
    LayerShellQt::Interface KF6::GlobalAccel
)

enable_testing()
add_executable(overexile-projection-tests test_projection.cpp)
target_link_libraries(overexile-projection-tests PRIVATE Qt6::Core Qt6::Gui)
add_test(NAME native_projection_pixels COMMAND overexile-projection-tests)

add_executable(overexile-projection-bench EXCLUDE_FROM_ALL benchmark_projection.cpp)
target_link_libraries(overexile-projection-bench PRIVATE Qt6::Core Qt6::Gui)

add_executable(overexile-projection-mailbox-tests test_projection_mailbox.cpp)
target_link_libraries(overexile-projection-mailbox-tests PRIVATE Qt6::Core)
add_test(NAME native_projection_mailbox COMMAND overexile-projection-mailbox-tests)

# Private compositor test fixture, not part of the application runtime.
add_executable(overexile-hotkey-test-owner test_hotkey_owner.cpp)
target_link_libraries(overexile-hotkey-test-owner PRIVATE Qt6::Core Qt6::Gui KF6::GlobalAccel)

add_executable(overexile-auth-navigation-tests test_auth_navigation.cpp)
target_link_libraries(overexile-auth-navigation-tests PRIVATE Qt6::Core)
add_test(NAME native_auth_navigation COMMAND overexile-auth-navigation-tests)

add_executable(overexile-focus-preparation-tests test_focus_preparation.cpp)
add_test(NAME native_focus_preparation COMMAND overexile-focus-preparation-tests)
find_program(NODE_EXECUTABLE node)
if(NODE_EXECUTABLE)
    add_test(NAME native_kwin_focus_guard COMMAND "${NODE_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/test_focus_guard.js")
endif()
