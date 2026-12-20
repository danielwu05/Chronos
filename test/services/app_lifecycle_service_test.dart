// ignore_for_file: deprecated_member_use
import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_lifecycle_service.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:window_manager/legacy.dart';

void main() {
  tearDown(() {
    PlatformServices.setTestOverride(null);
    AppLifecycleService.instance.setAppVisibilityHooksForTest();
  });

  test('resolveDataDir uses LOCALAPPDATA on Windows and HOME on Linux', () {
    expect(
      AppLifecycleService.resolveDataDir(
        isWindows: true,
        isDev: false,
        env: const {'LOCALAPPDATA': r'C:\Users\Alice\AppData\Local'},
      ),
      r'C:\Users\Alice\AppData\Local\chronos',
    );
    expect(
      AppLifecycleService.resolveDataDir(
        isWindows: true,
        isDev: true,
        env: const {'LOCALAPPDATA': r'C:\Users\Alice\AppData\Local'},
      ),
      r'C:\Users\Alice\AppData\Local\chronos-dev',
    );
    expect(
      AppLifecycleService.resolveDataDir(
        isWindows: false,
        isDev: false,
        env: const {'HOME': '/home/alice'},
      ),
      '/home/alice/.local/share/chronos',
    );
  });

  test('Windows release lifecycle enables autostart, prevents close to tray, and registers app.json', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_win_lifecycle_rel_');
    try {
      final releaseDir = Directory('${tmp.path}/chronos')..createSync(recursive: true);
      File('${releaseDir.path}/.uninstalling').writeAsStringSync('stale');

      final regCalls = <(String, List<String>)>[];
      PlatformServices.setTestOverride(
        WindowsPlatformServices(
          processRunner: (exe, args, {environment}) async {
            regCalls.add((exe, args));
            return ProcessResult(0, 0, '', '');
          },
        ),
      );

      bool? preventCloseSet;
      WindowListener? addedListener;
      var trayInitCount = 0;
      var hiddenCount = 0;
      const exePath = r'C:\Program Files\Chronos\chronos_app.exe';

      await AppLifecycleService.instance.start(
        isLinuxOverride: false,
        isWindowsOverride: true,
        isDevOverride: false,
        envOverride: {'LOCALAPPDATA': tmp.path},
        executablePathOverride: exePath,
        setPreventCloseOverride: (prevent) async {
          preventCloseSet = prevent;
        },
        addWindowListenerOverride: (listener) {
          addedListener = listener;
        },
        initTrayOverride: () async {
          trayInitCount++;
        },
        hideWindowOverride: () {
          hiddenCount++;
        },
        skipTimersForTest: true,
      );

      expect(preventCloseSet, isTrue);
      expect(addedListener, same(AppLifecycleService.instance));
      expect(trayInitCount, 1);

      // Process registration wrote app.json and cleared .uninstalling.
      expect(File('${releaseDir.path}/.uninstalling').existsSync(), isFalse);
      final stateFile = File('${releaseDir.path}/app.json');
      expect(stateFile.existsSync(), isTrue);
      final decoded = jsonDecode(stateFile.readAsStringSync()) as Map<String, dynamic>;
      expect(decoded['pid'], pid);
      expect(decoded['exe'], exePath);

      // Autostart delegated to WindowsPlatformServices (reg.exe add HKCU\...\Run).
      expect(regCalls.length, 1);
      expect(regCalls.single.$1, 'reg.exe');
      expect(regCalls.single.$2, WindowsPlatformServices.buildRegAddArgs(exePath));

      // Closing the window hides it instead of quitting.
      AppLifecycleService.instance.onWindowClose();
      expect(hiddenCount, 1);
    } finally {
      tmp.deleteSync(recursive: true);
    }
  });

  test('Windows dev lifecycle never enables autostart, never prevents close, and cleans dev app.json leftovers', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_win_lifecycle_dev_');
    try {
      final releaseDir = Directory('${tmp.path}/chronos')..createSync(recursive: true);
      final leftover = File('${releaseDir.path}/app.json')
        ..writeAsStringSync(r'{"pid":999,"exe":"C:\\repo\\build\\windows\\x64\\runner\\Debug\\chronos_app.exe"}');

      var regCalled = false;
      PlatformServices.setTestOverride(
        WindowsPlatformServices(
          processRunner: (exe, args, {environment}) async {
            regCalled = true;
            return ProcessResult(0, 0, '', '');
          },
        ),
      );

      var preventCloseCalled = false;
      var trayInitCalled = false;

      await AppLifecycleService.instance.start(
        isLinuxOverride: false,
        isWindowsOverride: true,
        isDevOverride: true,
        envOverride: {'LOCALAPPDATA': tmp.path},
        executablePathOverride: r'C:\repo\build\windows\x64\runner\Debug\chronos_app.exe',
        setPreventCloseOverride: (_) async {
          preventCloseCalled = true;
        },
        initTrayOverride: () async {
          trayInitCalled = true;
        },
        skipTimersForTest: true,
      );

      expect(regCalled, isFalse);
      expect(preventCloseCalled, isFalse);
      expect(trayInitCalled, isFalse);
      expect(leftover.existsSync(), isFalse);
      expect(File('${tmp.path}/chronos-dev/app.json').existsSync(), isFalse);
    } finally {
      tmp.deleteSync(recursive: true);
    }
  });

  test('unsupported platform skips desktop lifecycle setup', () async {
    var autostartCalled = false;
    var preventCloseCalled = false;
    PlatformServices.setTestOverride(
      WindowsPlatformServices(
        processRunner: (_, _, {environment}) async {
          autostartCalled = true;
          return ProcessResult(0, 0, '', '');
        },
      ),
    );

    await AppLifecycleService.instance.start(
      isLinuxOverride: false,
      isWindowsOverride: false,
      isDevOverride: false,
      setPreventCloseOverride: (_) async {
        preventCloseCalled = true;
      },
      skipTimersForTest: true,
    );

    expect(autostartCalled, isFalse);
    expect(preventCloseCalled, isFalse);
  });

  test('window visibility events and heartbeat send visible true/false including blur', () async {
    final reported = <bool>[];
    var windowVisible = false;
    var showCalls = 0;
    var hideCalls = 0;

    AppLifecycleService.instance.setAppVisibilityHooksForTest(
      reportAppVisibility: (v) async => reported.add(v),
      isWindowVisible: () async => windowVisible,
      showWindow: () async {
        showCalls++;
        windowVisible = true;
      },
      hideWindow: () {
        hideCalls++;
        windowVisible = false;
      },
    );

    await AppLifecycleService.instance.showWindow();
    expect(showCalls, 1);
    expect(reported, [true]);

    // Blur reports false immediately so the pill reappears when focus leaves Chronos.
    AppLifecycleService.instance.onWindowBlur();
    await Future<void>.delayed(Duration.zero);
    expect(reported, [true, false]);

    // Heartbeat while visible and focused renews true.
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    expect(reported, [true, false, true, true]);

    // Minimize -> false; restore -> true; focus -> true; close -> false.
    AppLifecycleService.instance.onWindowMinimize();
    windowVisible = false;
    await Future<void>.delayed(Duration.zero);
    expect(reported, [true, false, true, true, false]);

    // Repeated heartbeat while hidden does not spam false.
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    expect(reported, [true, false, true, true, false]);

    AppLifecycleService.instance.onWindowRestore();
    windowVisible = true;
    await Future<void>.delayed(Duration.zero);
    AppLifecycleService.instance.onWindowFocus();
    await Future<void>.delayed(Duration.zero);
    expect(reported, [true, false, true, true, false, true, true]);

    AppLifecycleService.instance.onWindowClose();
    await Future<void>.delayed(Duration.zero);
    expect(hideCalls, 1);
    expect(windowVisible, isFalse);
    expect(reported, [true, false, true, true, false, true, true, false]);

    // If window becomes hidden without an event, heartbeat reports false once.
    windowVisible = true;
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    windowVisible = false;
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    expect(reported, [true, false, true, true, false, true, true, false, true, false]);
  });

  test('heartbeat and window move require visible, not minimized, and focused', () async {
    final reported = <bool>[];
    var isVisible = true;
    var isMinimized = false;
    var isFocused = true;

    AppLifecycleService.instance.setAppVisibilityHooksForTest(
      reportAppVisibility: (v) async => reported.add(v),
      windowIsVisible: () async => isVisible,
      windowIsMinimized: () async => isMinimized,
      windowIsFocused: () async => isFocused,
    );

    // Visible + not minimized + focused -> true.
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    expect(reported, [true]);

    // Unfocused -> false.
    isFocused = false;
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    expect(reported, [true, false]);

    // Focused again -> true; minimized -> false.
    isFocused = true;
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    isMinimized = true;
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    expect(reported, [true, false, true, false]);

    // Not minimized, focused, but not visible -> stays false (not reported again).
    isMinimized = false;
    isVisible = false;
    await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
    expect(reported, [true, false, true, false]);

    // Moving the window reevaluates visibility.
    isVisible = true;
    AppLifecycleService.instance.onWindowMoved();
    await Future<void>.delayed(Duration.zero);
    expect(reported, [true, false, true, false, true]);

    isFocused = false;
    AppLifecycleService.instance.onWindowMove();
    await Future<void>.delayed(Duration.zero);
    expect(reported, [true, false, true, false, true, false]);
  });

  test('reportAppVisibility posts JSON payload to /api/pill/app-visible', () async {
    final received = <(String, String, Map<String, dynamic>)>[];
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((req) async {
      final body = await utf8.decoder.bind(req).join();
      received.add((req.method, req.uri.path, jsonDecode(body) as Map<String, dynamic>));
      req.response
        ..statusCode = HttpStatus.ok
        ..write('{"success":true}')
        ..close();
    });

    try {
      AppLifecycleService.instance.setAppVisibilityHooksForTest(
        pillApiBase: 'http://127.0.0.1:${server.port}',
      );
      await AppLifecycleService.instance.reportAppVisibility(true);
      await AppLifecycleService.instance.reportAppVisibility(false);

      expect(received.length, 2);
      expect(received[0].$1, 'POST');
      expect(received[0].$2, '/api/pill/app-visible');
      expect(received[0].$3, {'visible': true});
      expect(received[1].$1, 'POST');
      expect(received[1].$2, '/api/pill/app-visible');
      expect(received[1].$3, {'visible': false});
    } finally {
      await server.close(force: true);
    }
  });

  test('W-16: Windows dev mode still registers visibility listener and reports app-visible without tray/autostart', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_win_dev_vis_');
    try {
      WindowListener? addedListener;
      var preventCloseCalled = false;
      var hideCalls = 0;
      final reported = <bool>[];

      await AppLifecycleService.instance.start(
        isLinuxOverride: false,
        isWindowsOverride: true,
        isDevOverride: true,
        envOverride: {'LOCALAPPDATA': tmp.path},
        setPreventCloseOverride: (_) async {
          preventCloseCalled = true;
        },
        addWindowListenerOverride: (listener) {
          addedListener = listener;
        },
        hideWindowOverride: () {
          hideCalls++;
        },
        reportAppVisibilityOverride: (v) async => reported.add(v),
        isWindowVisibleOverride: () async => true,
        skipTimersForTest: true,
      );

      expect(addedListener, same(AppLifecycleService.instance));
      expect(preventCloseCalled, isFalse);

      await AppLifecycleService.instance.syncWindowVisibilityHeartbeat();
      expect(reported, [true]);

      // Closing in dev mode reports false and does NOT hide the window to tray.
      AppLifecycleService.instance.onWindowClose();
      await Future<void>.delayed(Duration.zero);
      expect(hideCalls, 0);
      expect(reported, [true, false]);
    } finally {
      tmp.deleteSync(recursive: true);
    }
  });

  test('LINUX-BOOT: dev mode keeps Linux release autostart/app.json and removes debug leftovers', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_linux_boot_dev_');
    try {
      PlatformServices.setTestOverride(LinuxPlatformServices());
      final autostartFile = File('${tmp.path}/.config/autostart/chronos.desktop')
        ..parent.createSync(recursive: true);
      final appJsonFile = File('${tmp.path}/.local/share/chronos/app.json')
        ..parent.createSync(recursive: true);

      const releaseExe = '/home/user/chronos/build/linux/x64/release/bundle/chronos_app';
      autostartFile.writeAsStringSync(
        '[Desktop Entry]\nExec="$releaseExe" --background\n',
      );
      appJsonFile.writeAsStringSync(jsonEncode({'pid': 1234, 'exe': releaseExe}));

      await AppLifecycleService.instance.start(
        isLinuxOverride: true,
        isWindowsOverride: false,
        isDevOverride: true,
        envOverride: {'HOME': tmp.path},
        executablePathOverride: '/home/user/chronos/build/linux/x64/debug/bundle/chronos_app',
        addWindowListenerOverride: (_) {},
        skipTimersForTest: true,
      );

      expect(autostartFile.existsSync(), isTrue);
      expect(appJsonFile.existsSync(), isTrue);

      const debugExe = '/home/user/chronos/build/linux/x64/debug/bundle/chronos_app';
      autostartFile.writeAsStringSync(
        '[Desktop Entry]\nExec="$debugExe" --background\n',
      );
      appJsonFile.writeAsStringSync(jsonEncode({'pid': 1234, 'exe': debugExe}));

      await AppLifecycleService.instance.start(
        isLinuxOverride: true,
        isWindowsOverride: false,
        isDevOverride: true,
        envOverride: {'HOME': tmp.path},
        executablePathOverride: '/other/dev/chronos_app',
        addWindowListenerOverride: (_) {},
        skipTimersForTest: true,
      );

      expect(autostartFile.existsSync(), isFalse);
      expect(appJsonFile.existsSync(), isFalse);

      const customDevExe = '/custom/dev/chronos_app';
      autostartFile.writeAsStringSync(
        '[Desktop Entry]\nExec="$customDevExe" --background\n',
      );
      appJsonFile.writeAsStringSync(jsonEncode({'pid': 1234, 'exe': customDevExe}));

      await AppLifecycleService.instance.start(
        isLinuxOverride: true,
        isWindowsOverride: false,
        isDevOverride: true,
        envOverride: {'HOME': tmp.path},
        executablePathOverride: customDevExe,
        addWindowListenerOverride: (_) {},
        skipTimersForTest: true,
      );

      expect(autostartFile.existsSync(), isFalse);
      expect(appJsonFile.existsSync(), isFalse);
    } finally {
      tmp.deleteSync(recursive: true);
    }
  });

  test('LINUX-BOOT: dev mode keeps Windows Release app.json and removes Windows Debug app.json', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_win_boot_dev_');
    try {
      final appJsonFile = File('${tmp.path}/chronos/app.json')
        ..parent.createSync(recursive: true);

      const releaseExe = r'C:\Users\dev\chronos\build\windows\x64\runner\Release\chronos_app.exe';
      appJsonFile.writeAsStringSync(jsonEncode({'pid': 1234, 'exe': releaseExe}));

      await AppLifecycleService.instance.start(
        isLinuxOverride: false,
        isWindowsOverride: true,
        isDevOverride: true,
        envOverride: {'LOCALAPPDATA': tmp.path},
        executablePathOverride: r'C:\Users\dev\chronos\build\windows\x64\runner\Debug\chronos_app.exe',
        addWindowListenerOverride: (_) {},
        skipTimersForTest: true,
      );

      expect(appJsonFile.existsSync(), isTrue);

      const debugExe = r'C:\Users\dev\chronos\build\windows\x64\runner\Debug\chronos_app.exe';
      appJsonFile.writeAsStringSync(jsonEncode({'pid': 1234, 'exe': debugExe}));

      await AppLifecycleService.instance.start(
        isLinuxOverride: false,
        isWindowsOverride: true,
        isDevOverride: true,
        envOverride: {'LOCALAPPDATA': tmp.path},
        executablePathOverride: r'C:\other\chronos_app.exe',
        addWindowListenerOverride: (_) {},
        skipTimersForTest: true,
      );

      expect(appJsonFile.existsSync(), isFalse);
    } finally {
      tmp.deleteSync(recursive: true);
    }
  });

  test('LAUNCH-RAISE-L: Linux autostart .desktop includes StartupNotify and StartupWMClass', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_linux_autostart_');
    try {
      final services = LinuxPlatformServices();
      final ok = await services.enableAutostart(
        executablePath: '/opt/chronos/chronos_app',
        homeOverride: tmp.path,
      );
      expect(ok, isTrue);
      final content = File('${tmp.path}/.config/autostart/chronos.desktop').readAsStringSync();
      expect(content, contains('StartupNotify=true'));
      expect(content, contains('StartupWMClass=com.example.chronos_app'));
    } finally {
      tmp.deleteSync(recursive: true);
    }
  });

  test('LAUNCH-RAISE-L: install.sh and vm-linux-run.sh .desktop templates include StartupNotify and StartupWMClass', () {
    for (final path in ['scripts/install.sh', 'scripts/vm-linux-run.sh']) {
      final content = File(path).readAsStringSync();
      expect(content, contains('StartupNotify=true'), reason: path);
      expect(content, contains('StartupWMClass=com.example.chronos_app'), reason: path);
    }
  });

  test('LAUNCH-RAISE-L: AppLifecycleService .desktop generator includes StartupNotify and StartupWMClass', () async {
    final content = AppLifecycleService.buildDesktopEntryContent('/opt/chronos/chronos_app');
    expect(content, contains('Exec="/opt/chronos/chronos_app"'));
    expect(content, contains('StartupNotify=true'));
    expect(content, contains('StartupWMClass=com.example.chronos_app'));

    final tmp = Directory.systemTemp.createTempSync('chronos_linux_desktop_');
    try {
      PlatformServices.setTestOverride(LinuxPlatformServices());
      await AppLifecycleService.instance.start(
        isLinuxOverride: true,
        isWindowsOverride: false,
        isDevOverride: false,
        envOverride: {'HOME': tmp.path},
        executablePathOverride: '/opt/chronos/chronos_app',
        setPreventCloseOverride: (_) async {},
        addWindowListenerOverride: (_) {},
        initTrayOverride: () async {},
        skipTimersForTest: true,
      );
      final menuDesktop = File('${tmp.path}/.local/share/applications/chronos.desktop');
      final autostartDesktop = File('${tmp.path}/.config/autostart/chronos.desktop');
      expect(menuDesktop.existsSync(), isTrue);
      expect(autostartDesktop.existsSync(), isTrue);
      expect(menuDesktop.readAsStringSync(), contains('StartupNotify=true'));
      expect(menuDesktop.readAsStringSync(), contains('StartupWMClass=com.example.chronos_app'));
      expect(autostartDesktop.readAsStringSync(), contains('StartupNotify=true'));
      expect(autostartDesktop.readAsStringSync(), contains('StartupWMClass=com.example.chronos_app'));
    } finally {
      tmp.deleteSync(recursive: true);
    }
  });
}
