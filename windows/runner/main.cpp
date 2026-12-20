#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>
#include <cwchar>

#include "flutter_window.h"
#include "utils.h"

namespace {

constexpr const wchar_t kFlutterWindowClassName[] = L"FLUTTER_RUNNER_WIN32_WINDOW";
#ifdef _DEBUG
constexpr const wchar_t kSingleInstanceMutexName[] = L"Local\\ChronosSingleInstanceDev";
#else
constexpr const wchar_t kSingleInstanceMutexName[] = L"Local\\ChronosSingleInstance";
#endif

struct FindChronosWindowState {
  HWND best = nullptr;
};

BOOL CALLBACK EnumChronosWindowsProc(HWND hwnd, LPARAM lparam) {
  auto* state = reinterpret_cast<FindChronosWindowState*>(lparam);
  wchar_t cls[128] = {};
  if (::GetClassNameW(hwnd, cls, 128) == 0) {
    return TRUE;
  }
  if (wcscmp(cls, kFlutterWindowClassName) != 0) {
    return TRUE;
  }
  wchar_t title[256] = {};
  ::GetWindowTextW(hwnd, title, 256);
  if (wcsstr(title, L"Chronos") != nullptr) {
    state->best = hwnd;
    return FALSE;
  }
  if (state->best == nullptr) {
    state->best = hwnd;
  }
  return TRUE;
}

void FocusExistingChronosWindow() {
  FindChronosWindowState state;
  ::EnumWindows(EnumChronosWindowsProc, reinterpret_cast<LPARAM>(&state));
  HWND existing = state.best;
  if (existing == nullptr) {
    existing = ::FindWindowW(kFlutterWindowClassName, nullptr);
  }
  if (existing == nullptr) {
    return;
  }
  if (!::IsWindowVisible(existing)) {
    ::ShowWindow(existing, SW_SHOW);
  }
  if (::IsIconic(existing)) {
    ::ShowWindow(existing, SW_RESTORE);
  }
  ::BringWindowToTop(existing);
  ::SetForegroundWindow(existing);
}

}  // namespace

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE prev,
                      _In_ wchar_t *command_line, _In_ int show_command) {
  HANDLE instance_mutex = ::CreateMutexW(nullptr, FALSE, kSingleInstanceMutexName);
  if (instance_mutex != nullptr && ::GetLastError() == ERROR_ALREADY_EXISTS) {
    if (command_line == nullptr || wcsstr(command_line, L"--background") == nullptr) {
      FocusExistingChronosWindow();
    }
    ::CloseHandle(instance_mutex);
    return EXIT_SUCCESS;
  }

  // Attach to console when present (e.g., 'flutter run') or create a
  // new console when running with a debugger.
  if (!::AttachConsole(ATTACH_PARENT_PROCESS) && ::IsDebuggerPresent()) {
    CreateAndAttachConsole();
  }

  // Initialize COM, so that it is available for use in the library and/or
  // plugins.
  ::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

  flutter::DartProject project(L"data");

  std::vector<std::string> command_line_arguments =
      GetCommandLineArguments();

  project.set_dart_entrypoint_arguments(std::move(command_line_arguments));

  FlutterWindow window(project);
  Win32Window::Point origin(10, 10);
  Win32Window::Size size(1100, 760);
  if (!window.Create(L"Chronos", origin, size)) {
    if (instance_mutex != nullptr) {
      ::CloseHandle(instance_mutex);
    }
    return EXIT_FAILURE;
  }
  window.SetQuitOnClose(true);

  ::MSG msg;
  while (::GetMessage(&msg, nullptr, 0, 0)) {
    ::TranslateMessage(&msg);
    ::DispatchMessage(&msg);
  }

  ::CoUninitialize();
  if (instance_mutex != nullptr) {
    ::CloseHandle(instance_mutex);
  }
  return EXIT_SUCCESS;
}
