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

# Exercise the shared browser bridge when the Linux WebKit test stack is installed.
find_program(XVFB_RUN xvfb-run)
find_program(WEBKIT_TEST_PYTHON python3 HINTS /usr/bin)
if(XVFB_RUN AND WEBKIT_TEST_PYTHON)
    execute_process(COMMAND "${WEBKIT_TEST_PYTHON}" -c "import gi; gi.require_version('Gtk', '3.0'); gi.require_version('WebKit2', '4.1')"
        RESULT_VARIABLE WEBKIT_TEST_STATUS ERROR_QUIET)
    if(WEBKIT_TEST_STATUS EQUAL 0)
        add_test(NAME bridge_toolbar_and_guides COMMAND "${XVFB_RUN}" -a "${WEBKIT_TEST_PYTHON}"
            "${CMAKE_CURRENT_SOURCE_DIR}/../../tests/bridge-webkit.py" --current-toolbar-only)
        add_test(NAME bridge_passive_shortcut COMMAND "${XVFB_RUN}" -a "${WEBKIT_TEST_PYTHON}"
            "${CMAKE_CURRENT_SOURCE_DIR}/../../tests/bridge-webkit.py" --passive-shortcut-only)
        add_test(NAME bridge_languages COMMAND "${XVFB_RUN}" -a "${WEBKIT_TEST_PYTHON}"
            "${CMAKE_CURRENT_SOURCE_DIR}/../../tests/bridge-webkit.py" --locale-only)
        add_test(NAME bridge_appearance COMMAND "${XVFB_RUN}" -a "${WEBKIT_TEST_PYTHON}"
            "${CMAKE_CURRENT_SOURCE_DIR}/../../tests/bridge-webkit.py" --themes-only)
        add_test(NAME bridge_version_controls COMMAND "${XVFB_RUN}" -a "${WEBKIT_TEST_PYTHON}"
            "${CMAKE_CURRENT_SOURCE_DIR}/../../tests/bridge-webkit.py" --version-only)
    endif()
endif()
