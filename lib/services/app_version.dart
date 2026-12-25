import 'dart:io';

/// Chronos version baked in at build time by CI:
/// `flutter build linux --dart-define=CHRONOS_VERSION=X.Y.Z`.
/// Local/dev builds report `0.0.0-dev` and never self-update.
const String appVersion = String.fromEnvironment('CHRONOS_VERSION', defaultValue: '0.0.0-dev');

/// GitHub repository that publishes signed releases.
const String updateRepository = 'danielwu05/Chronos';

String get _home => Platform.environment['HOME'] ?? '/tmp';

/// Root of the self-managed install: `~/.local/share/chronos/app`
/// (`versions/X.Y.Z/` + `current -> versions/X.Y.Z`).
String installRootFor([String? homeOverride]) =>
    '${homeOverride ?? _home}/.local/share/chronos/app';

/// Root-only protected bundle directory installed by Chronos Guard.
const String guardBundleRoot = '/usr/local/lib/chronos/bundle';

/// True when this process runs from the installed release tree (not from a source checkout).
bool isRunningFromInstallRoot({
  String? executablePath,
  String? homeOverride,
  bool? isWindowsOverride,
  Map<String, String>? environmentOverride,
}) {
  final exe = executablePath ?? Platform.resolvedExecutable;
  if (isWindowsOverride ?? Platform.isWindows) {
    // W-RELEASE-AS-DEV: o instalador põe o app em {autopf}\Chronos (windows/installer/chronos.iss).
    String norm(String p) => p.replaceAll('/', r'\').toLowerCase();
    final env = environmentOverride ?? Platform.environment;
    final exeN = norm(exe);
    for (final key in const ['ProgramFiles', 'ProgramFiles(x86)', 'ProgramW6432']) {
      final root = env[key]?.trim() ?? '';
      if (root.isEmpty) continue;
      var r = norm(root);
      while (r.endsWith(r'\')) {
        r = r.substring(0, r.length - 1);
      }
      if (exeN.startsWith('$r\\chronos\\')) return true;
    }
    return false;
  }
  return exe.startsWith('${installRootFor(homeOverride)}/') ||
      exe.startsWith('$guardBundleRoot/');
}

/// Only installed release builds look for updates. Android has no install folder: there the version baked in by CI
/// is what tells a release from a dev build.
bool get isReleaseBuild => !appVersion.endsWith('-dev') && (Platform.isAndroid || isRunningFromInstallRoot());
