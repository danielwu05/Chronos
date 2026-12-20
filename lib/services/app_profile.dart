import 'dart:io';

import 'package:flutter/foundation.dart';

/// Returns true when QA semantics should be forced: only in dev profile
/// (`isDev == true`) AND `CHRONOS_QA_SEMANTICS=1`. Release builds never enable it.
bool shouldForceQaSemantics({
  required bool isDev,
  required Map<String, String> env,
}) {
  if (!isDev) return false;
  return env['CHRONOS_QA_SEMANTICS'] == '1';
}

/// Release vs dev profile (mirrors `rust/src/profile.rs`).
///
/// Debug builds (`flutter run`, `flutter build linux --debug`, `scripts/dev.sh`) are the
/// **dev** profile and run side by side with the installed release:
/// separate ports (5545/5546), data dir (`~/.local/share/chronos-dev`), database
/// (`chronos-dev.db`) and daemon service; no autostart, closing quits, no debug-free
/// restrictions, and it never touches system integrations (browser policies/extensions,
/// guard, DNS, launcher wrappers).
class ChronosProfile {
  static bool? _isDevOverride;

  /// Test override for dev profile behavior.
  static set isDevOverride(bool? value) => _isDevOverride = value;

  /// Debug builds are dev; unit tests (`FLUTTER_TEST`) behave like release.
  static bool get isDev =>
      _isDevOverride ?? (kDebugMode && !Platform.environment.containsKey('FLUTTER_TEST'));

  /// Returns true when policies should be applied: always in release, and in dev only
  /// when `CHRONOS_DEV_APPLY_POLICIES=1` is explicitly set in the environment.
  static bool shouldDevApplyPolicies({
    bool? isDevOverride,
    Map<String, String>? env,
  }) {
    final dev = isDevOverride ?? isDev;
    if (!dev) return true;
    final raw = (env ?? Platform.environment)['CHRONOS_DEV_APPLY_POLICIES'];
    return raw == '1';
  }

  /// Divisor de tempo para QA no perfil dev (`CHRONOS_QA_TIMESCALE`).
  /// No perfil release é SEMPRE 1, ignorando qualquer variável de ambiente.
  static int qaTimescaleFor({required bool isDev, String? rawEnv}) {
    if (!isDev) return 1;
    final parsed = int.tryParse(rawEnv?.trim() ?? '');
    if (parsed == null || parsed < 1) return 1;
    return parsed;
  }

  static int get qaTimescale => qaTimescaleFor(
        isDev: isDev,
        rawEnv: Platform.environment['CHRONOS_QA_TIMESCALE'],
      );

  /// Divide uma `Duration` pelo fator de QA (mínimo 1 s para durações >= 1 s).
  /// No perfil release devolve `d` intacta.
  static Duration scaleDuration(Duration d) {
    if (d.inSeconds <= 0) return d;
    final factor = qaTimescale;
    if (factor <= 1) return d;
    final scaled = d.inSeconds ~/ factor;
    return Duration(seconds: scaled < 1 ? 1 : scaled);
  }

  static int get apiPort => isDev ? 5545 : 4545;
  static int get proxyPort => isDev ? 5546 : 4546;
  static String get apiBase => 'http://127.0.0.1:$apiPort';
  static String get dataDirName => isDev ? 'chronos-dev' : 'chronos';
  static String get dbFileName => isDev ? 'chronos-dev.db' : 'chronos.db';
  static String get daemonServiceName => isDev ? 'chronos-proxy-dev.service' : 'chronos-proxy.service';

  static String? _nonEmpty(String? v) {
    final trimmed = v?.trim();
    return (trimmed == null || trimmed.isEmpty) ? null : trimmed;
  }

  /// Resolves the profile data directory (`~/.local/share/chronos[-dev]` on Linux,
  /// `%LOCALAPPDATA%\chronos[-dev]` on Windows), matching `rust/src/profile.rs`.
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
      final sep = base.startsWith('/') ? '/' : (base.contains(r'\') ? r'\' : '/');
      final cleanBase = base.replaceAll(RegExp(r'[\\/]+$'), '');
      return '$cleanBase$sep$dirName';
    }
    final home = _nonEmpty(e['HOME']) ?? '/tmp';
    return '$home/.local/share/$dirName';
  }

  static String get dataDir =>
      resolveDataDir(isWindows: Platform.isWindows, isDev: isDev);

  /// Release data dir: the CA/PAC are shared so the dev daemon can intercept with the
  /// certificate browsers already trust.
  static String get releaseDataDir =>
      resolveDataDir(isWindows: Platform.isWindows, isDev: false);

  static const String devUnavailableMessage =
      'Indisponível no modo dev: o ambiente de desenvolvimento não altera navegadores nem o sistema.';
}
