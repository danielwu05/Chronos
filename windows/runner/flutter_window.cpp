#include "flutter_window.h"

#include <commctrl.h>
#include <optional>

#include "flutter/generated_plugin_registrant.h"

namespace {

constexpr UINT kChronosFocusWindowMsg = WM_APP + 0x43;
constexpr UINT_PTR kFlutterViewSubclassId = 1;

LRESULT CALLBACK FlutterViewSubclassProc(HWND hwnd,
                                         UINT message,
                                         WPARAM wparam,
                                         LPARAM lparam,
                                         UINT_PTR subclass_id,
                                         DWORD_PTR /*ref_data*/) {
  if (message == WM_NCDESTROY) {
    RemoveWindowSubclass(hwnd, FlutterViewSubclassProc, subclass_id);
  } else if (message == WM_GETOBJECT) {
    // Flutter 3.47.x AccessibilityBridge::CreateRemoveReparentedNodesUpdate can
    // dereference a null AXNode parent (0xc0000005 / 0xc000041d in
    // flutter_windows.dll) when background Windows UIA crawlers/automation
    // activate semantics. Only expose the engine's accessibility bridge when
    // an actual screen reader is active.
    BOOL screen_reader = FALSE;
    SystemParametersInfoW(SPI_GETSCREENREADER, 0, &screen_reader, 0);
    if (!screen_reader) {
      return DefWindowProcW(hwnd, message, wparam, lparam);
    }
  }
  return DefSubclassProc(hwnd, message, wparam, lparam);
}

}  // namespace

FlutterWindow::FlutterWindow(const flutter::DartProject& project)
    : project_(project) {}

FlutterWindow::~FlutterWindow() {}

bool FlutterWindow::OnCreate() {
  if (!Win32Window::OnCreate()) {
    return false;
  }

  RECT frame = GetClientArea();

  // The size here must match the window dimensions to avoid unnecessary surface
  // creation / destruction in the startup path.
  flutter_controller_ = std::make_unique<flutter::FlutterViewController>(
      frame.right - frame.left, frame.bottom - frame.top, project_);
  // Ensure that basic setup of the controller was successful.
  if (!flutter_controller_->engine() || !flutter_controller_->view()) {
    return false;
  }
  RegisterPlugins(flutter_controller_->engine());
  child_view_hwnd_ = flutter_controller_->view()->GetNativeWindow();
  SetChildContent(child_view_hwnd_);
  if (child_view_hwnd_ != nullptr) {
    SetWindowSubclass(child_view_hwnd_, FlutterViewSubclassProc,
                      kFlutterViewSubclassId, 0);
  }

  flutter_controller_->engine()->SetNextFrameCallback([&]() {
    this->Show();
  });

  // Flutter can complete the first frame before the "show window" callback is
  // registered. The following call ensures a frame is pending to ensure the
  // window is shown. It is a no-op if the first frame hasn't completed yet.
  flutter_controller_->ForceRedraw();

  return true;
}

void FlutterWindow::OnDestroy() {
  if (child_view_hwnd_ != nullptr) {
    RemoveWindowSubclass(child_view_hwnd_, FlutterViewSubclassProc,
                         kFlutterViewSubclassId);
    child_view_hwnd_ = nullptr;
  }
  if (flutter_controller_) {
    flutter_controller_ = nullptr;
  }

  Win32Window::OnDestroy();
}

LRESULT
FlutterWindow::MessageHandler(HWND hwnd, UINT const message,
                              WPARAM const wparam,
                              LPARAM const lparam) noexcept {
  if (message == kChronosFocusWindowMsg) {
    if (!IsWindowVisible(hwnd)) {
      ShowWindow(hwnd, SW_SHOW);
    }
    if (IsIconic(hwnd)) {
      ShowWindow(hwnd, SW_RESTORE);
    }
    BringWindowToTop(hwnd);
    SetForegroundWindow(hwnd);
    return 0;
  }

  // Give Flutter, including plugins, an opportunity to handle window messages.
  if (flutter_controller_) {
    std::optional<LRESULT> result =
        flutter_controller_->HandleTopLevelWindowProc(hwnd, message, wparam,
                                                      lparam);
    if (result) {
      return *result;
    }
  }

  switch (message) {
    case WM_FONTCHANGE:
      flutter_controller_->engine()->ReloadSystemFonts();
      break;
  }

  return Win32Window::MessageHandler(hwnd, message, wparam, lparam);
}
