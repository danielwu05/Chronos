// ignore_for_file: deprecated_member_use
import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:tray_manager/legacy.dart';
import 'package:window_manager/legacy.dart';

import '../src/rust/api/grayscale.dart';
import '../src/rust/api/simple.dart';
import 'app_profile.dart';
import 'browser_extension_installer.dart';
import 'chronos_daemon_service.dart';
import 'chronos_guard_service.dart';
import 'web_block_server.dart';

/// Keeps Chronos running in the background:
/// - closing the window only hides it (single instance: reopening from the menu or tray
///   brings it back);
/// - it starts at login (`--background`) and the `chronos_proxy` daemon relaunches it if
///   the process is killed (see `app.json`);
/// - the only way out is [uninstall], which is refused while anti-cheat is active.
class AppLifecycleService with WindowListener, TrayListener {
  AppLifecycleService._();
  static final AppLifecycleService instance = AppLifecycleService._();

  /// Set when the user picks "Desinstalar…" from the tray; the UI listens and opens the dialog.
  final ValueNotifier<int> uninstallRequests = ValueNotifier(0);

  static String? _nonEmpty(String? v) {
    final trimmed = v?.trim();
    return (trimmed == null || trimmed.isEmpty) ? null : trimmed;
  }

  static String _joinPath(String base, String child) {
    final sep = base.startsWith('/') ? '/' : (base.contains(r'\') ? r'\' : '/');
    final cleanBase = base.replaceAll(RegExp(r'[\\/]+$'), '');
    return '$cleanBase$sep$child';
  }

  static String resolveDataDir({
    required bool isWindows,
    required bool isDev,
    Map<String, String>? env,
  }) {
    final e = env ?? Platform.environment;
    final dirName = isDev ? 'chronos-dev' : 'chronos';
    if (isWindows) {
      final base = _nonEmpty(e['LOCALAPPDATA']) ??
          _nonEmpty(e['USERPROFILE']) ??
          _nonEmpty(e['HOME']) ??
          '/tmp';
      return _joinPath(base, dirName);
    }
    final home = _nonEmpty(e['HOME']) ?? '/tmp';
    return '$home/.local/share/$dirName';
  }

  static String get _home =>
      _nonEmpty(Platform.environment['HOME']) ??
      _nonEmpty(Platform.environment['USERPROFILE']) ??
      '/tmp';
  static String get chronosDataDir =>
      resolveDataDir(isWindows: Platform.isWindows, isDev: ChronosProfile.isDev);
  static String get appStateFile => _joinPath(chronosDataDir, 'app.json');
  static String get uninstallingMarker => _joinPath(chronosDataDir, '.uninstalling');
  static String get autostartFile =>
      PlatformServices.current.autostartFilePath() ?? '$_home/.config/autostart/chronos.desktop';

  static bool isBackgroundLaunch(List<String> args) => args.contains('--background');

  Future<void> start({
    @visibleForTesting bool? isLinuxOverride,
    @visibleForTesting bool? isWindowsOverride,
    @visibleForTesting bool? isDevOverride,
    @visibleForTesting Map<String, String>? envOverride,
    @visibleForTesting String? executablePathOverride,
    @visibleForTesting bool? guardInstalledOverride,
    @visibleForTesting String? guardBinaryPathOverride,
    @visibleForTesting String? bundleDirOverride,
    @visibleForTesting Future<void> Function(bool prevent)? setPreventCloseOverride,
    @visibleForTesting void Function(WindowListener listener)? addWindowListenerOverride,
    @visibleForTesting Future<void> Function()? initTrayOverride,
    @visibleForTesting void Function()? hideWindowOverride,
    @visibleForTesting Future<void> Function()? showWindowOverride,
    @visibleForTesting Future<void> Function(bool visible)? reportAppVisibilityOverride,
    @visibleForTesting Future<bool> Function()? isWindowVisibleOverride,
    @visibleForTesting String? pillApiBaseOverride,
    @visibleForTesting bool skipTimersForTest = false,
  }) async {
    final isLinux = isLinuxOverride ?? Platform.isLinux;
    final isWindows = isWindowsOverride ?? Platform.isWindows;
    if (!isLinux && !isWindows) return;

    final isDev = isDevOverride ?? ChronosProfile.isDev;
    final dataDir = resolveDataDir(
      isWindows: isWindows,
      isDev: isDev,
      env: envOverride,
    );
    final releaseDir = resolveDataDir(
      isWindows: isWindows,
      isDev: false,
      env: envOverride,
    );

    _isDevMode = isDev;
    _reportAppVisibilityOverride = reportAppVisibilityOverride;
    _isWindowVisibleOverride = isWindowVisibleOverride;
    _pillApiBaseOverride = pillApiBaseOverride;
    _lastReportedWindowVisible = null;
    final addWindowListener = addWindowListenerOverride ?? windowManager.addListener;
    addWindowListener(this);

    if (isDev) {
      // Dev builds close normally, never autostart and are never relaunched,
      // but still report window visibility so "hide pill when app is open" works in dev.
      _removeDevLeftovers(
        isLinux: isLinux,
        releaseDir: releaseDir,
        homeOverride: envOverride?['HOME'],
        devExecutablePath: executablePathOverride,
      );
      if (!skipTimersForTest) {
        _visibilityHeartbeat?.cancel();
        _visibilityHeartbeat = Timer.periodic(
          const Duration(seconds: 5),
          (_) => unawaited(syncWindowVisibilityHeartbeat()),
        );
        unawaited(syncWindowVisibilityHeartbeat());
      }
      return;
    }

    _hideWindowOverride = hideWindowOverride;
    _showWindowOverride = showWindowOverride;
    final setPreventClose = setPreventCloseOverride ?? windowManager.setPreventClose;
    final exePath = executablePathOverride ?? Platform.resolvedExecutable;

    await setPreventClose(true);
    await _registerProcess(dataDir: dataDir, exePath: exePath);
    final launchExePath = isLinux
        ? resolveLinuxLaunchExecutablePath(
            executablePath: exePath,
            isDevOverride: isDev,
            guardInstalledOverride: guardInstalledOverride,
            guardBinaryPathOverride: guardBinaryPathOverride,
            bundleDirOverride: bundleDirOverride,
          )
        : exePath;
    await _writeAutostart(
      exePath: launchExePath,
      homeOverride: envOverride?['HOME'],
      isDevOverride: isDev,
      guardInstalledOverride: guardInstalledOverride,
      guardBinaryPathOverride: guardBinaryPathOverride,
      bundleDirOverride: bundleDirOverride,
    );
    if (isLinux) {
      await _writeDesktopEntry(
        exePath: launchExePath,
        homeOverride: envOverride?['HOME'],
      );
      if (!Platform.environment.containsKey('FLUTTER_TEST')) {
        ChronosGuardService.onLinuxGuardInstalled = () async {
          await refreshLinuxLaunchEntries(
            exePath: exePath,
            homeOverride: envOverride?['HOME'],
          );
          await ChronosDaemonService.refreshDaemonAfterGuardInstall();
        };
      }
    }
    if (initTrayOverride != null) {
      await initTrayOverride();
    } else {
      unawaited(_initTray());
      if (isLinux) {
        _watchTrayHost();
      }
    }
    if (!skipTimersForTest) {
      _visibilityHeartbeat?.cancel();
      _trayTime?.cancel();
      _trayTime = Timer.periodic(const Duration(seconds: 5), (_) => _updateTrayTime());
      unawaited(syncWindowVisibilityHeartbeat());
      ChronosDaemonEvents.instance.revision.removeListener(_onDaemonStateChanged);
      ChronosDaemonEvents.instance.revision.addListener(_onDaemonStateChanged);
    }
  }

  bool _isDevMode = false;
  Timer? _visibilityHeartbeat;
  void Function()? _hideWindowOverride;
  Future<void> Function()? _showWindowOverride;
  Future<void> Function(bool visible)? _reportAppVisibilityOverride;
  Future<bool> Function()? _isWindowVisibleOverride;
  Future<bool> Function()? _windowIsVisibleOverride;
  Future<bool> Function()? _windowIsMinimizedOverride;
  Future<bool> Function()? _windowIsFocusedOverride;
  String? _pillApiBaseOverride;
  bool? _lastReportedWindowVisible;

  @visibleForTesting
  void setAppVisibilityHooksForTest({
    Future<void> Function(bool visible)? reportAppVisibility,
    Future<bool> Function()? isWindowVisible,
    Future<bool> Function()? windowIsVisible,
    Future<bool> Function()? windowIsMinimized,
    Future<bool> Function()? windowIsFocused,
    Future<void> Function()? showWindow,
    void Function()? hideWindow,
    String? pillApiBase,
    bool isDevMode = false,
  }) {
    _reportAppVisibilityOverride = reportAppVisibility;
    _isWindowVisibleOverride = isWindowVisible;
    _windowIsVisibleOverride = windowIsVisible;
    _windowIsMinimizedOverride = windowIsMinimized;
    _windowIsFocusedOverride = windowIsFocused;
    _showWindowOverride = showWindow;
    _hideWindowOverride = hideWindow;
    _pillApiBaseOverride = pillApiBase;
    _isDevMode = isDevMode;
    _lastReportedWindowVisible = null;
  }

  Future<void> reportAppVisibility(bool visible) async {
    _lastReportedWindowVisible = visible;
    final override = _reportAppVisibilityOverride;
    if (override != null) {
      await override(visible);
      return;
    }
    if (_pillApiBaseOverride == null && Platform.environment.containsKey('FLUTTER_TEST')) {
      return;
    }
    if (_pillApiBaseOverride == null && Platform.isWindows) {
      try {
        setDesktopPillAppVisible(visible: visible);
      } catch (_) {}
    }
    final base = _pillApiBaseOverride ??
        (WebBlockServer.isRunning ? 'http://127.0.0.1:${WebBlockServer.port}' : ChronosProfile.apiBase);
    final client = HttpClient()..connectionTimeout = const Duration(milliseconds: 500);
    try {
      final req = await client
          .postUrl(Uri.parse('$base/api/pill/app-visible'))
          .timeout(const Duration(milliseconds: 800));
      req.headers.contentType = ContentType.json;
      req.write(jsonEncode({'visible': visible}));
      final res = await req.close().timeout(const Duration(milliseconds: 800));
      await res.drain<void>().timeout(const Duration(milliseconds: 800));
    } catch (_) {
    } finally {
      client.close(force: true);
    }
  }

  Future<bool> _isWindowCurrentlyVisible() async {
    final override = _isWindowVisibleOverride;
    if (override != null) {
      return await override();
    }
    try {
      final visible = await (_windowIsVisibleOverride ?? windowManager.isVisible)();
      if (!visible) return false;
      final minimized = await (_windowIsMinimizedOverride ?? windowManager.isMinimized)();
      if (minimized) return false;
      return await (_windowIsFocusedOverride ?? windowManager.isFocused)();
    } catch (_) {
      return false;
    }
  }

  Future<void> syncWindowVisibilityHeartbeat() async {
    final visible = await _isWindowCurrentlyVisible();
    if (visible) {
      await reportAppVisibility(true);
    } else if (_lastReportedWindowVisible == true) {
      await reportAppVisibility(false);
    }
  }

  Future<void> _onDaemonStateChanged() async {
    try {
      if (getDesktopPillEnabled() != _trayMenuPillOn) {
        await _setTrayMenu();
      }
    } catch (_) {}
  }

  Timer? _trayTime;
  String? _trayIconKey;

  /// The tray icon shows the minutes left of what is being counted (colored by
  /// urgency) and the tooltip the exact time; back to the normal icon otherwise.
  Future<void> _updateTrayTime() async {
    unawaited(syncWindowVisibilityHeartbeat());
    // The pill can also be hidden from its own panel: keep the menu label in sync.
    try {
      if (getDesktopPillEnabled() != _trayMenuPillOn) await _setTrayMenu();
    } catch (_) {}
    TimeLeftDto? t;
    try {
      t = getTimeLeftNow();
    } catch (_) {}
    final key = t == null ? 'default' : '${t.label}:${t.urgency}';
    try {
      if (key != _trayIconKey) {
        final png = t == null ? null : renderTrayIcon(label: t.label, urgency: t.urgency);
        if (png == null) {
          await trayManager.setIcon('assets/tray_icon.png');
        } else {
          await trayManager.setIcon('data:image/png;base64,${base64Encode(png)}');
        }
        _trayIconKey = key;
      }
      await trayManager.setToolTip(
        t == null ? tr.chronos : tr.trayTempoRestante(t.name, _hms(t.remainingSeconds.toInt())),
      );
    } catch (_) {}
  }

  static String _hms(int s) {
    final v = s < 0 ? 0 : s;
    String two(int n) => n.toString().padLeft(2, '0');
    return v >= 3600 ? '${v ~/ 3600}:${two(v % 3600 ~/ 60)}:${two(v % 60)}' : '${two(v ~/ 60)}:${two(v % 60)}';
  }

  static String desktopEntryFilePath({String? homeOverride}) =>
      '${homeOverride ?? _home}/.local/share/applications/chronos.desktop';

  static String get desktopEntryFile => desktopEntryFilePath();

  /// Builds the `.desktop` menu entry content for [executablePath].
  static String buildDesktopEntryContent(String executablePath) => '''[Desktop Entry]
Type=Application
Name=Chronos
Comment=Foco e tempo de tela
Exec="$executablePath"
Icon=preferences-system-time
Terminal=false
Categories=Utility;
StartupNotify=true
StartupWMClass=com.example.chronos_app
''';

  /// Menu entry: launching it activates the single running instance, which shows the
  /// window (the only way back when no tray is available).
  Future<void> _writeDesktopEntry({String? exePath, String? homeOverride}) async {
    try {
      final f = File(desktopEntryFilePath(homeOverride: homeOverride));
      final content = buildDesktopEntryContent(exePath ?? Platform.resolvedExecutable);
      if (f.existsSync() && f.readAsStringSync() == content) return;
      await f.parent.create(recursive: true);
      await f.writeAsString(content, flush: true);
    } catch (_) {}
  }

  Timer? _trayWatch;
  String? _trayHostOwner;

  /// At login Chronos may start before the panel's tray (StatusNotifierWatcher); the
  /// icon is only registered when the watcher exists. Re-register whenever the watcher
  /// appears or restarts (e.g. waybar reload).
  void _watchTrayHost() {
    _trayHostOwner = null;
    _trayWatch?.cancel();
    _trayWatch = Timer.periodic(const Duration(seconds: 3), (_) async {
      final owner = await _statusNotifierWatcherOwner();
      if (owner == null || owner == _trayHostOwner) return;
      final first = _trayHostOwner == null;
      _trayHostOwner = owner;
      // The first sighting right after startup is the watcher _initTray already used.
      if (first && _trayHadHost) return;
      try {
        await trayManager.destroy();
      } catch (_) {}
      await _initTray();
    });
  }

  bool _trayHadHost = false;
  bool _trayListening = false;

  static Future<String?> _statusNotifierWatcherOwner() async {
    try {
      final r = await Process.run('busctl', ['--user', 'status', 'org.kde.StatusNotifierWatcher']);
      if (r.exitCode != 0) return null;
      final m = RegExp(r'^PID=(\d+)', multiLine: true).firstMatch(r.stdout.toString());
      return m?.group(1);
    } catch (_) {
      return null;
    }
  }

  /// Earlier dev builds registered autostart/relaunch pointing at a debug build
  /// (`.../build/linux/x64/debug/...`, `...\build\windows\x64\runner\Debug\...`,
  /// or the dev executable itself): remove those so only the release build autostarts.
  /// Never delete entries pointing to a `/release/` or `\Release\` bundle.
  void _removeDevLeftovers({
    bool? isLinux,
    String? releaseDir,
    String? homeOverride,
    String? devExecutablePath,
  }) {
    final linux = isLinux ?? Platform.isLinux;
    final relDir = releaseDir ??
        resolveDataDir(isWindows: !linux && Platform.isWindows, isDev: false);
    final normDevExe = (devExecutablePath ?? Platform.resolvedExecutable)
        .replaceAll(r'\\', '/')
        .replaceAll(r'\', '/');
    final candidates = <String>[
      if (linux)
        PlatformServices.current.autostartFilePath(homeOverride: homeOverride) ??
            '$_home/.config/autostart/chronos.desktop',
      _joinPath(relDir, 'app.json'),
    ];
    for (final path in candidates) {
      try {
        final f = File(path);
        if (!f.existsSync()) continue;
        final rawText = f.readAsStringSync();
        final normText = rawText.replaceAll(r'\\', '/').replaceAll(r'\', '/');
        if (normText.contains('/release/') ||
            normText.contains('/Release/') ||
            normText.contains('/usr/local/lib/chronos/bundle/')) {
          continue;
        }
        final isDebugLeftover =
            normText.contains('/build/linux/x64/debug/') ||
            normText.contains('/build/windows/x64/runner/Debug/') ||
            normText.contains('/build/windows/x64/runner/debug/') ||
            (normDevExe.isNotEmpty && normText.contains(normDevExe));
        if (isDebugLeftover) {
          f.deleteSync();
        }
      } catch (_) {}
    }
  }

  /// Records pid + executable so the daemon/pill can relaunch or reopen Chronos (see `app.json`).
  Future<void> _registerProcess({String? dataDir, String? exePath}) async {
    try {
      final dir = dataDir ?? chronosDataDir;
      final statePath = _joinPath(dir, 'app.json');
      final markerPath = _joinPath(dir, '.uninstalling');
      await Directory(dir).create(recursive: true);
      final marker = File(markerPath);
      if (marker.existsSync()) marker.deleteSync();
      final tmp = File('$statePath.tmp');
      await tmp.writeAsString(
        jsonEncode({'pid': pid, 'exe': exePath ?? Platform.resolvedExecutable}),
        flush: true,
      );
      tmp.renameSync(statePath);
    } catch (_) {}
  }

  static String resolveLinuxLaunchExecutablePath({
    required String executablePath,
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
  }) =>
      LinuxPlatformServices.resolveLaunchExecutablePath(
        executablePath: executablePath,
        isDevOverride: isDevOverride,
        guardInstalledOverride: guardInstalledOverride,
        guardBinaryPathOverride: guardBinaryPathOverride,
        bundleDirOverride: bundleDirOverride,
      );

  Future<void> refreshLinuxLaunchEntries({
    String? exePath,
    String? homeOverride,
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
  }) async {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    if (isDev) return;
    final launchExePath = resolveLinuxLaunchExecutablePath(
      executablePath: exePath ?? Platform.resolvedExecutable,
      isDevOverride: isDev,
      guardInstalledOverride: guardInstalledOverride,
      guardBinaryPathOverride: guardBinaryPathOverride,
      bundleDirOverride: bundleDirOverride,
    );
    await _writeAutostart(
      exePath: launchExePath,
      homeOverride: homeOverride,
      isDevOverride: isDev,
      guardInstalledOverride: guardInstalledOverride,
      guardBinaryPathOverride: guardBinaryPathOverride,
      bundleDirOverride: bundleDirOverride,
    );
    await _writeDesktopEntry(
      exePath: launchExePath,
      homeOverride: homeOverride,
    );
  }

  Future<bool> _writeAutostart({
    String? exePath,
    String? homeOverride,
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
  }) {
    final current = PlatformServices.current;
    final resolvedExe = exePath ?? Platform.resolvedExecutable;
    if (current is LinuxPlatformServices) {
      return current.enableAutostart(
        executablePath: resolvedExe,
        homeOverride: homeOverride,
        isDevOverride: isDevOverride,
        guardInstalledOverride: guardInstalledOverride,
        guardBinaryPathOverride: guardBinaryPathOverride,
        bundleDirOverride: bundleDirOverride,
      );
    }
    return current.enableAutostart(
      executablePath: resolvedExe,
      homeOverride: homeOverride,
    );
  }

  Future<void> _initTray() async {
    _trayHadHost = Platform.isLinux ? await _statusNotifierWatcherOwner() != null : true;
    try {
      if (!_trayListening) {
        trayManager.addListener(this);
        _trayListening = true;
      }
      await trayManager.setIcon('assets/tray_icon.png');
      await trayManager.setToolTip(tr.chronos);
      _trayIconKey = null; // a recreated tray gets the time icon back on the next update
      await _setTrayMenu();
    } catch (e) {
      debugPrint('Chronos tray indisponível: $e');
    }
  }

  bool? _trayMenuPillOn;

  /// Tray menu; the pill item reflects whether the desktop pill is shown.
  Future<void> _setTrayMenu() async {
    var pillOn = true;
    try {
      pillOn = getDesktopPillEnabled();
    } catch (_) {}
    _trayMenuPillOn = pillOn;
    await trayManager.setContextMenu(Menu(items: [
      MenuItem(key: 'open', label: tr.abrirChronos),
      MenuItem(key: 'pill', label: pillOn ? tr.esconderPilula : tr.mostrarPilula),
      MenuItem.separator(),
      MenuItem(key: 'uninstall', label: tr.desinstalarChronos),
    ]));
  }

  Future<void> showWindow() async {
    final showOverride = _showWindowOverride;
    if (showOverride != null) {
      await showOverride();
    } else {
      if (await windowManager.isMinimized()) {
        await windowManager.restore();
      }
      await windowManager.show();
      await windowManager.focus();
    }
    await reportAppVisibility(true);
  }

  Future<void> hideWindow() async {
    final hideOverride = _hideWindowOverride;
    if (hideOverride != null) {
      hideOverride();
    } else {
      await windowManager.hide();
    }
    await reportAppVisibility(false);
  }

  @override
  void onWindowFocus() {
    unawaited(reportAppVisibility(true));
  }

  @override
  void onWindowBlur() {
    unawaited(reportAppVisibility(false));
  }

  @override
  void onWindowRestore() {
    unawaited(reportAppVisibility(true));
  }

  @override
  void onWindowMinimize() {
    unawaited(reportAppVisibility(false));
  }

  @override
  void onWindowMove() {
    unawaited(syncWindowVisibilityHeartbeat());
  }

  @override
  void onWindowMoved() {
    unawaited(syncWindowVisibilityHeartbeat());
  }

  @override
  void onWindowEvent(String eventName) {
    if (eventName == 'show') {
      unawaited(reportAppVisibility(true));
    } else if (eventName == 'hide') {
      unawaited(reportAppVisibility(false));
    }
  }

  @override
  void onWindowClose() {
    if (_isDevMode) {
      if (Platform.isWindows) {
        try {
          restoreSystemGrayscale();
        } catch (_) {}
      }
      unawaited(reportAppVisibility(false));
      return;
    }
    // Closing never quits Chronos: it keeps tracking time in the background.
    unawaited(hideWindow());
  }

  @override
  void onTrayIconMouseDown() => showWindow();

  @override
  void onTrayIconRightMouseDown() => trayManager.popUpContextMenu();

  @override
  void onTrayMenuItemClick(MenuItem menuItem) {
    switch (menuItem.key) {
      case 'open':
        showWindow();
      case 'pill':
        () async {
          var on = true;
          try {
            on = getDesktopPillEnabled();
          } catch (_) {}
          await setDesktopPillEnabled(enabled: !on);
          await _setTrayMenu();
        }();
      case 'uninstall':
        showWindow();
        uninstallRequests.value++;
    }
  }

  /// Fully removes Chronos (extensions, guard, daemon, autostart, installed app files)
  /// and, when [deleteData] is true, the database and all local data. Refused while
  /// anti-cheat is active. Returns an error message, or exits the process on success.
  Future<String?> uninstall({required bool deleteData, required String dbPath}) async {
    try {
      final ac = await getAntiCheatState();
      if (ac.isActive) {
        return tr.antiBurlaAtivoOChronosNao;
      }
    } catch (_) {}

    // Stop the daemon from relaunching us while we tear everything down.
    try {
      await Directory(chronosDataDir).create(recursive: true);
      File(uninstallingMarker).writeAsStringSync(DateTime.now().toIso8601String());
    } catch (_) {}

    // Extensions + root guard (asks for the admin password when the guard is installed).
    final res = await ChronosGuardService.verifyAntiCheatAndUninstall();
    if (!res.success) {
      try {
        File(uninstallingMarker).deleteSync();
      } catch (_) {}
      return res.message;
    }
    await BrowserExtensionInstaller.removeExtensionFromUserBrowsers();

    // Daemon service & autostart.
    await PlatformServices.current.disableAutostart();
    if (Platform.isLinux) {
      final unit = ChronosDaemonService.serviceName;
      await Process.run('systemctl', ['--user', 'disable', '--now', unit]);
      for (final p in [
        '$_home/.config/systemd/user/$unit',
        appStateFile,
        '$_home/.local/share/applications/chronos.desktop',
      ]) {
        try {
          final f = File(p);
          if (f.existsSync()) f.deleteSync();
        } catch (_) {}
      }
      await Process.run('systemctl', ['--user', 'daemon-reload']);
    } else {
      try {
        final f = File(appStateFile);
        if (f.existsSync()) f.deleteSync();
      } catch (_) {}
    }

    // Installed release files (never the source checkout).
    for (final d in [_joinPath(chronosDataDir, 'app'), _joinPath(chronosDataDir, 'bin')]) {
      try {
        final dir = Directory(d);
        if (dir.existsSync()) dir.deleteSync(recursive: true);
      } catch (_) {}
    }

    if (deleteData) {
      for (final suffix in ['', '-wal', '-shm', '-journal']) {
        try {
          final f = File('$dbPath$suffix');
          if (f.existsSync()) f.deleteSync();
        } catch (_) {}
      }
      try {
        final dir = Directory(chronosDataDir);
        if (dir.existsSync()) dir.deleteSync(recursive: true);
      } catch (_) {}
    }

    _visibilityHeartbeat?.cancel();
    _trayTime?.cancel();
    if (Platform.isWindows) {
      try {
        restoreSystemGrayscale();
      } catch (_) {}
    }
    try {
      await trayManager.destroy();
    } catch (_) {}
    await windowManager.setPreventClose(false);
    exit(0);
  }
}
