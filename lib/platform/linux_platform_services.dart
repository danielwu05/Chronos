import 'dart:async';
import 'dart:io';

import '../services/app_profile.dart';
import 'platform_services.dart';

typedef LinuxProcessRunner = Future<ProcessResult> Function(
  String executable,
  List<String> arguments,
);

class _BrowserSpec {
  final String id;
  final String name;
  final String family;
  final List<String> binaries;
  final List<String> relConfigDirs;
  final String? policyPath;
  final String? flatpakAppId;
  final String? flatpakRelConfig;

  const _BrowserSpec({
    required this.id,
    required this.name,
    required this.family,
    required this.binaries,
    required this.relConfigDirs,
    this.policyPath,
    this.flatpakAppId,
    this.flatpakRelConfig,
  });
}

/// Linux implementation of [PlatformServices] (`notify-send`, DND queries, `xdg-open`,
/// native/Flatpak browser discovery, and XDG `.desktop` autostart).
class LinuxPlatformServices extends PlatformServices {
  final LinuxProcessRunner _runProcess;

  LinuxPlatformServices({LinuxProcessRunner? processRunner})
      : _runProcess = processRunner ?? Process.run;

  static const List<_BrowserSpec> _browserSpecs = [
    _BrowserSpec(
      id: 'chrome',
      name: 'Google Chrome',
      family: 'chromium',
      binaries: ['google-chrome', 'google-chrome-stable', '/opt/google/chrome/google-chrome'],
      relConfigDirs: ['.config/google-chrome'],
      policyPath: '/etc/opt/chrome/policies/managed/chronos-focus.json',
      flatpakAppId: 'com.google.Chrome',
      flatpakRelConfig: 'config/google-chrome',
    ),
    _BrowserSpec(
      id: 'chrome-beta',
      name: 'Google Chrome Beta',
      family: 'chromium',
      binaries: ['google-chrome-beta', '/opt/google/chrome-beta/google-chrome'],
      relConfigDirs: ['.config/google-chrome-beta'],
      policyPath: '/etc/opt/chrome-beta/policies/managed/chronos-focus.json',
    ),
    _BrowserSpec(
      id: 'chrome-unstable',
      name: 'Google Chrome Unstable',
      family: 'chromium',
      binaries: ['google-chrome-unstable', '/opt/google/chrome-unstable/google-chrome'],
      relConfigDirs: ['.config/google-chrome-unstable'],
      policyPath: '/etc/opt/chrome-unstable/policies/managed/chronos-focus.json',
    ),
    _BrowserSpec(
      id: 'chromium',
      name: 'Chromium',
      family: 'chromium',
      binaries: ['chromium', 'chromium-browser', '/usr/bin/chromium', '/snap/bin/chromium'],
      relConfigDirs: ['.config/chromium'],
      policyPath: '/etc/chromium/policies/managed/chronos-focus.json',
      flatpakAppId: 'org.chromium.Chromium',
      flatpakRelConfig: 'config/chromium',
    ),
    _BrowserSpec(
      id: 'brave',
      name: 'Brave Browser',
      family: 'chromium',
      binaries: ['brave', 'brave-browser', 'brave-bin', '/opt/brave.com/brave/brave', '/snap/bin/brave'],
      relConfigDirs: ['.config/BraveSoftware/Brave-Browser'],
      policyPath: '/etc/brave/policies/managed/chronos-focus.json',
      flatpakAppId: 'com.brave.Browser',
      flatpakRelConfig: 'config/BraveSoftware/Brave-Browser',
    ),
    _BrowserSpec(
      id: 'edge',
      name: 'Microsoft Edge',
      family: 'chromium',
      binaries: ['microsoft-edge', 'microsoft-edge-stable', '/opt/microsoft/msedge/msedge'],
      relConfigDirs: ['.config/microsoft-edge'],
      policyPath: '/etc/opt/edge/policies/managed/chronos-focus.json',
      flatpakAppId: 'com.microsoft.Edge',
      flatpakRelConfig: 'config/microsoft-edge',
    ),
    _BrowserSpec(
      id: 'vivaldi',
      name: 'Vivaldi',
      family: 'chromium',
      binaries: ['vivaldi', 'vivaldi-stable', '/opt/vivaldi/vivaldi'],
      relConfigDirs: ['.config/vivaldi'],
      policyPath: '/etc/vivaldi/policies/managed/chronos-focus.json',
      flatpakAppId: 'com.vivaldi.Vivaldi',
      flatpakRelConfig: 'config/vivaldi',
    ),
    _BrowserSpec(
      id: 'opera',
      name: 'Opera',
      family: 'chromium',
      binaries: ['opera', '/usr/lib/opera/opera', '/snap/bin/opera'],
      relConfigDirs: ['.config/opera'],
      policyPath: '/etc/opera/policies/managed/chronos-focus.json',
      flatpakAppId: 'com.opera.Opera',
      flatpakRelConfig: 'config/opera',
    ),
    _BrowserSpec(
      id: 'thorium',
      name: 'Thorium',
      family: 'chromium',
      binaries: ['thorium-browser', '/opt/thorium/thorium-browser'],
      relConfigDirs: ['.config/thorium'],
      policyPath: '/etc/thorium/policies/managed/chronos-focus.json',
    ),
    _BrowserSpec(
      id: 'firefox',
      name: 'Firefox',
      family: 'firefox',
      binaries: ['firefox', '/opt/firefox-bin/firefox', '/usr/bin/firefox', '/snap/bin/firefox'],
      relConfigDirs: ['.config/mozilla/firefox', '.mozilla/firefox'],
      policyPath: '/etc/firefox/policies/policies.json',
      flatpakAppId: 'org.mozilla.firefox',
      flatpakRelConfig: '.mozilla/firefox',
    ),
    _BrowserSpec(
      id: 'firefox-esr',
      name: 'Firefox ESR',
      family: 'firefox',
      binaries: ['firefox-esr', '/usr/bin/firefox-esr'],
      relConfigDirs: ['.mozilla/firefox'],
      policyPath: '/etc/firefox-esr/policies/policies.json',
    ),
    _BrowserSpec(
      id: 'librewolf',
      name: 'LibreWolf',
      family: 'firefox',
      binaries: ['librewolf', '/usr/bin/librewolf'],
      relConfigDirs: ['.librewolf'],
      policyPath: '/etc/librewolf/policies/policies.json',
      flatpakAppId: 'io.gitlab.librewolf-community',
      flatpakRelConfig: '.librewolf',
    ),
    _BrowserSpec(
      id: 'zen',
      name: 'Zen Browser',
      family: 'firefox',
      binaries: ['zen-browser', '/opt/zen-browser-bin/zen-bin'],
      relConfigDirs: ['.zen'],
      policyPath: '/etc/zen-browser/policies/policies.json',
      flatpakAppId: 'app.zen_browser.zen',
      flatpakRelConfig: '.zen',
    ),
    _BrowserSpec(
      id: 'floorp',
      name: 'Floorp',
      family: 'firefox',
      binaries: ['floorp', '/usr/bin/floorp', '/opt/floorp/floorp'],
      relConfigDirs: ['.floorp'],
      policyPath: '/etc/floorp/policies/policies.json',
      flatpakAppId: 'one.ablaze.floorp',
      flatpakRelConfig: '.floorp',
    ),
    _BrowserSpec(
      id: 'waterfox',
      name: 'Waterfox',
      family: 'firefox',
      binaries: ['waterfox', '/usr/bin/waterfox', '/opt/waterfox/waterfox'],
      relConfigDirs: ['.waterfox'],
      policyPath: '/etc/waterfox/policies/policies.json',
      flatpakAppId: 'net.waterfox.waterfox',
      flatpakRelConfig: '.waterfox',
    ),
  ];

  @override
  String get name => 'linux';

  @override
  Future<bool> sendNotification({
    required String title,
    required String body,
    String urgency = 'normal',
    int expireTimeMs = 5000,
    String appName = 'Chronos Focus',
    String? tag,
    String? actionLabel,
    FutureOr<void> Function()? onAction,
  }) async {
    try {
      final exe = File('/usr/bin/notify-send').existsSync() ? '/usr/bin/notify-send' : 'notify-send';
      final baseArgs = <String>[
        '-u',
        urgency,
        '-t',
        expireTimeMs.toString(),
        '-a',
        appName,
      ];
      final hasAction = actionLabel != null && actionLabel.trim().isNotEmpty;
      if (hasAction) {
        final argsWithAction = [
          ...baseArgs,
          '--action=reinstall=${actionLabel.trim()}',
          title,
          body,
        ];
        if (onAction != null) {
          unawaited(
            _runProcess(exe, argsWithAction).then((r) async {
              if (r.exitCode != 0) {
                await _runProcess(exe, [...baseArgs, title, body]);
              } else if (r.stdout.toString().trim() == 'reinstall') {
                await onAction();
              }
            }).catchError((_) {}),
          );
          return true;
        }
        final r = await _runProcess(exe, argsWithAction);
        if (r.exitCode == 0) return true;
      }
      final r = await _runProcess(exe, [...baseArgs, title, body]);
      return r.exitCode == 0;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> isDoNotDisturbOn() async {
    Future<String> out(String exe, List<String> args) async {
      try {
        final r = await _runProcess(exe, args).timeout(const Duration(seconds: 2));
        return r.exitCode == 0 ? r.stdout.toString().trim().toLowerCase() : '';
      } catch (_) {
        return '';
      }
    }

    if (await out('omarchy-shell', ['notifications', 'isDnd']) == 'on') return true;
    if ((await out('makoctl', ['mode'])).contains('do-not-disturb')) return true;
    if (await out('dunstctl', ['is-paused']) == 'true') return true;
    if (await out('swaync-client', ['-D']) == 'true') return true;
    if (await out('gsettings', ['get', 'org.gnome.desktop.notifications', 'show-banners']) == 'false') return true;
    return false;
  }

  Future<bool> _xdgOpen(String target) async {
    if (target.trim().isEmpty) return false;
    try {
      final exe = File('/usr/bin/xdg-open').existsSync() ? '/usr/bin/xdg-open' : 'xdg-open';
      final r = await Process.run(exe, [target]).timeout(const Duration(seconds: 5));
      return r.exitCode == 0;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> openUrl(String url) => _xdgOpen(url);

  @override
  Future<bool> openFile(String path) => _xdgOpen(path);

  static String? _findExecutableInPath(String name) {
    final pathEnv = Platform.environment['PATH'] ?? '/usr/local/bin:/usr/bin:/bin';
    for (final dir in pathEnv.split(':')) {
      if (dir.isEmpty) continue;
      final candidate = File('$dir/$name');
      if (candidate.existsSync()) return candidate.path;
    }
    return null;
  }

  /// Scans `.desktop` entries as a fallback for custom-installed browsers not on PATH.
  static String? _findDesktopExecutableForSpec(_BrowserSpec spec, String home) {
    final appDirs = [
      Directory('$home/.local/share/applications'),
      Directory('/usr/local/share/applications'),
      Directory('/usr/share/applications'),
    ];
    final names = spec.binaries
        .where((b) => !b.startsWith('/'))
        .map((b) => b.toLowerCase())
        .where((b) => b.isNotEmpty)
        .toSet();
    for (final dir in appDirs) {
      if (!dir.existsSync()) continue;
      try {
        for (final entry in dir.listSync()) {
          if (entry is! File || !entry.path.endsWith('.desktop')) continue;
          final base = entry.uri.pathSegments.last.toLowerCase();
          final stem = base.endsWith('.desktop') ? base.substring(0, base.length - 8) : base;
          if (!names.contains(stem) && stem != spec.id) continue;
          final lines = entry.readAsLinesSync();
          for (final line in lines) {
            if (!line.startsWith('Exec=')) continue;
            final rawCmd = line.substring(5).trim().split(RegExp(r'\s+')).first.replaceAll('"', '');
            if (rawCmd.isNotEmpty && File(rawCmd).existsSync()) {
              return rawCmd;
            }
          }
        }
      } catch (_) {}
    }
    return null;
  }

  @override
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  }) async {
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    final found = <DetectedBrowser>[];

    for (final spec in _browserSpecs) {
      String? resolvedExe;
      if (!skipBinaryCheckForTest) {
        for (final bin in spec.binaries) {
          if (bin.startsWith('/')) {
            if (File(bin).existsSync()) {
              resolvedExe = bin;
              break;
            }
          } else {
            resolvedExe = _findExecutableInPath(bin);
            if (resolvedExe != null) break;
          }
        }
        resolvedExe ??= _findDesktopExecutableForSpec(spec, home);
      }

      String? existingCfg;
      for (final rel in spec.relConfigDirs) {
        final d = Directory('$home/$rel');
        if (d.existsSync()) {
          existingCfg = d.path;
          break;
        }
      }

      // Never report two browsers for the same executable.
      if (resolvedExe != null && found.any((b) => b.executable == resolvedExe)) {
        resolvedExe = null;
      }
      if (resolvedExe != null || (skipBinaryCheckForTest && existingCfg != null)) {
        found.add(DetectedBrowser(
          id: spec.id,
          name: spec.name,
          family: spec.family,
          executable: resolvedExe ?? spec.binaries.first,
          configDir: existingCfg ?? '$home/${spec.relConfigDirs.first}',
          isConfigured: existingCfg != null,
          isFlatpak: false,
          policyPath: spec.policyPath,
        ));
      }
    }

    // Detect Flatpak installations cleanly preserving unique IDs & App IDs.
    String flatpakAppsRaw = flatpakListOutputOverride ?? '';
    if (flatpakListOutputOverride == null && !skipBinaryCheckForTest && _findExecutableInPath('flatpak') != null) {
      try {
        final fpRes = await Process.run('flatpak', ['list', '--app', '--columns=application']);
        if (fpRes.exitCode == 0) {
          flatpakAppsRaw = fpRes.stdout.toString();
        }
      } catch (_) {}
    }

    final installedFlatpaks = flatpakAppsRaw
        .split('\n')
        .map((e) => e.trim())
        .where((e) => e.isNotEmpty)
        .toSet();

    for (final spec in _browserSpecs) {
      final fpId = spec.flatpakAppId;
      if (fpId == null || !installedFlatpaks.contains(fpId)) continue;
      final relCfg = spec.flatpakRelConfig ?? spec.relConfigDirs.first;
      final fpConfigDir = '$home/.var/app/$fpId/$relCfg';
      found.add(DetectedBrowser(
        id: 'flatpak:${spec.id}',
        name: '${spec.name} (Flatpak)',
        family: spec.family,
        executable: 'flatpak run $fpId',
        configDir: fpConfigDir,
        isConfigured: Directory(fpConfigDir).existsSync(),
        isFlatpak: true,
        flatpakAppId: fpId,
        policyPath: spec.policyPath,
      ));
    }

    return found;
  }

  @override
  List<String> defaultChromiumConfigDirs({String? homeOverride}) {
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    return ['$home/.config/google-chrome', '$home/.config/chromium'];
  }

  @override
  List<String> firefoxConfigDirsFor(DetectedBrowser browser, {String? homeOverride}) {
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    final dirs = <String>{
      if (browser.configDir.isNotEmpty) browser.configDir,
    };
    if (browser.id == 'firefox') {
      dirs.add('$home/.config/mozilla/firefox');
      dirs.add('$home/.mozilla/firefox');
    }
    return dirs.toList();
  }

  @override
  List<String> allFirefoxConfigDirs({String? homeOverride}) {
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    return [
      for (final spec in _browserSpecs.where((s) => s.family == 'firefox'))
        for (final rel in spec.relConfigDirs) '$home/$rel',
    ];
  }

  @override
  List<Directory> discoverChromiumProfileDirs(String configDir) {
    final dir = Directory(configDir);
    if (!dir.existsSync()) return const [];
    final profiles = <Directory>[];
    for (final entry in dir.listSync()) {
      if (entry is! Directory) continue;
      final base = entry.uri.pathSegments.lastWhere((s) => s.isNotEmpty, orElse: () => '');
      if (base == 'Default' || base.startsWith('Profile ')) {
        profiles.add(entry);
      }
    }
    return profiles;
  }

  @override
  String? policyPathForBrowser(DetectedBrowser browser) {
    if (browser.policyPath != null) return browser.policyPath;
    for (final spec in _browserSpecs) {
      if (browser.id == spec.id ||
          browser.id == 'flatpak:${spec.id}' ||
          (browser.id == 'google-chrome' && spec.id == 'chrome')) {
        return spec.policyPath;
      }
    }
    return null;
  }

  @override
  String? autostartFilePath({String? homeOverride}) {
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    return '$home/.config/autostart/chronos.desktop';
  }

  @override
  Future<bool> isAutostartEnabled({String? homeOverride}) async {
    final path = autostartFilePath(homeOverride: homeOverride);
    if (path == null) return false;
    return File(path).existsSync();
  }

  static const String guardBinaryPath = '/usr/local/lib/chronos/chronos-guard';
  static const String guardBundleDir = '/usr/local/lib/chronos/bundle';
  static const String guardBundleAppPath = '$guardBundleDir/chronos_app';

  static bool isGuardBundleAppInstalled({
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
  }) {
    if (isDevOverride ?? ChronosProfile.isDev) return false;
    if (guardInstalledOverride != null) return guardInstalledOverride;
    final guardBin = guardBinaryPathOverride ?? guardBinaryPath;
    final bundleDir = bundleDirOverride ?? guardBundleDir;
    return File(guardBin).existsSync() && File('$bundleDir/chronos_app').existsSync();
  }

  static String resolveLaunchExecutablePath({
    required String executablePath,
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
  }) {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    if (!isDev &&
        isGuardBundleAppInstalled(
          isDevOverride: isDev,
          guardInstalledOverride: guardInstalledOverride,
          guardBinaryPathOverride: guardBinaryPathOverride,
          bundleDirOverride: bundleDirOverride,
        )) {
      return guardBundleAppPath;
    }
    return executablePath;
  }

  static String buildAutostartContent(String executablePath) => '''[Desktop Entry]
Type=Application
Name=Chronos
Comment=Chronos em segundo plano
Exec="$executablePath" --background
Icon=preferences-system-time
Terminal=false
X-GNOME-Autostart-enabled=true
NoDisplay=true
StartupNotify=true
StartupWMClass=com.example.chronos_app
''';

  @override
  Future<bool> enableAutostart({
    required String executablePath,
    String? homeOverride,
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
  }) async {
    final path = autostartFilePath(homeOverride: homeOverride);
    if (path == null) return false;
    try {
      final f = File(path);
      final resolvedExe = resolveLaunchExecutablePath(
        executablePath: executablePath,
        isDevOverride: isDevOverride,
        guardInstalledOverride: guardInstalledOverride,
        guardBinaryPathOverride: guardBinaryPathOverride,
        bundleDirOverride: bundleDirOverride,
      );
      final content = buildAutostartContent(resolvedExe);
      if (f.existsSync() && f.readAsStringSync() == content) return true;
      await f.parent.create(recursive: true);
      await f.writeAsString(content, flush: true);
      return true;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> disableAutostart({String? homeOverride}) async {
    final path = autostartFilePath(homeOverride: homeOverride);
    if (path == null) return false;
    try {
      final f = File(path);
      if (f.existsSync()) {
        await f.delete();
      }
      return true;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> setDnsAdultListPath(String? path) async => false;
}
