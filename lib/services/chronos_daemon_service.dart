import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import 'app_profile.dart';
import 'app_version.dart';
import 'package:chronos_app/services/extension_packager.dart';

/// Manages the persistent background `chronos_proxy` daemon (`127.0.0.1:4545` + `4546`)
/// via `systemd --user` so Firefox proxy filtering, Chrome extension sync, and `/blocked`
/// continue operating seamlessly even when the Flutter GUI window is closed.
class ChronosDaemonService {
  static const String guardBundleDir = '/usr/local/lib/chronos/bundle';
  static const String guardBundleProxyPath = '$guardBundleDir/chronos_proxy';
  static String? _lastDbPath;

  static Future<bool> refreshDaemonAfterGuardInstall() async {
    final db = _lastDbPath;
    if (db == null || db.isEmpty || ChronosProfile.isDev) return false;
    return ensureBackgroundDaemonRunning(dbPath: db);
  }

  static String get serviceName => ChronosProfile.daemonServiceName;

  static bool isGuardBundleInstalled({
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
  }) {
    if (isDevOverride ?? ChronosProfile.isDev) return false;
    if (guardInstalledOverride != null) return guardInstalledOverride;
    final guardBin = guardBinaryPathOverride ?? '/usr/local/lib/chronos/chronos-guard';
    final bundleDir = bundleDirOverride ?? guardBundleDir;
    return File(guardBin).existsSync() &&
        File('$bundleDir/chronos_proxy').existsSync();
  }

  static String resolveDaemonProxyExecutablePath({
    required String home,
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
  }) {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    if (!isDev &&
        isGuardBundleInstalled(
          isDevOverride: isDev,
          guardInstalledOverride: guardInstalledOverride,
          guardBinaryPathOverride: guardBinaryPathOverride,
          bundleDirOverride: bundleDirOverride,
        )) {
      return guardBundleProxyPath;
    }
    final dataDirName = isDev ? 'chronos-dev' : 'chronos';
    return '$home/.local/share/$dataDirName/bin/chronos_proxy';
  }

  static String buildSystemdUnitContent({
    required String proxyExePath,
    required String dbPath,
    required String caDir,
    bool? isDevOverride,
    int? qaTimescaleOverride,
  }) {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    final timescale = qaTimescaleOverride ?? ChronosProfile.qaTimescale;
    final devEnvLines = isDev
        ? 'Environment=CHRONOS_PROFILE=dev\n${timescale > 1 ? 'Environment=CHRONOS_QA_TIMESCALE=$timescale\n' : ''}'
        : '';
    return '''[Unit]
Description=Chronos Focus Filtering Proxy & Local API Daemon
After=default.target

[Service]
Type=simple
ExecStart=$proxyExePath --db $dbPath --ca-dir $caDir
${devEnvLines}Restart=always
RestartSec=1

[Install]
WantedBy=default.target
''';
  }

  @visibleForTesting
  static Future<({String proxyExePath, bool binaryUpdated, bool unitChanged})>
      prepareDaemonServiceFiles({
    required String dbPath,
    String? homeOverride,
    bool? isDevOverride,
    bool? guardInstalledOverride,
    String? guardBinaryPathOverride,
    String? bundleDirOverride,
    String? srcProxyPathOverride,
  }) async {
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    final dataDirName = isDev ? 'chronos-dev' : 'chronos';
    final svcName = isDev ? 'chronos-proxy-dev.service' : 'chronos-proxy.service';
    final caDir = '$home/.local/share/chronos/ca';
    final useGuardBundle = !isDev &&
        isGuardBundleInstalled(
          isDevOverride: isDev,
          guardInstalledOverride: guardInstalledOverride,
          guardBinaryPathOverride: guardBinaryPathOverride,
          bundleDirOverride: bundleDirOverride,
        );

    String proxyExePath;
    bool binaryUpdated = false;
    if (useGuardBundle) {
      // With Guard installed, run directly from root-only /usr/local/lib/chronos/bundle/
      // without copying chronos_proxy into user-writable ~/.local/share/chronos/bin.
      proxyExePath = guardBundleProxyPath;
    } else {
      final srcPath = srcProxyPathOverride ?? findPackagedProxyBinary();
      if (srcPath == null) {
        return (proxyExePath: '', binaryUpdated: false, unitChanged: false);
      }
      final binDir = Directory('$home/.local/share/$dataDirName/bin');
      final installedBin = File('${binDir.path}/chronos_proxy');
      await binDir.create(recursive: true);
      final srcFile = File(srcPath);
      if (srcFile.path != installedBin.path) {
        final identical = await _areFilesIdentical(srcFile, installedBin);
        if (!identical) {
          final tmpBin = File('${installedBin.path}.tmp.$pid');
          await srcFile.copy(tmpBin.path);
          await Process.run('chmod', ['0755', tmpBin.path]);
          await tmpBin.rename(installedBin.path);
          binaryUpdated = true;
        }
      }
      proxyExePath = installedBin.path;
    }

    final unitDir = Directory('$home/.config/systemd/user');
    await unitDir.create(recursive: true);
    final unitFile = File('${unitDir.path}/$svcName');
    final desiredUnit = buildSystemdUnitContent(
      proxyExePath: proxyExePath,
      dbPath: dbPath,
      caDir: caDir,
      isDevOverride: isDev,
    );
    final unitChanged = !unitFile.existsSync() || unitFile.readAsStringSync() != desiredUnit;
    if (unitChanged) {
      await unitFile.writeAsString(desiredUnit, flush: true);
    }
    return (proxyExePath: proxyExePath, binaryUpdated: binaryUpdated, unitChanged: unitChanged);
  }

  static String? findPackagedProxyBinary() {
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    // Installed releases always ship their matching daemon next to the app binary.
    if (isRunningFromInstallRoot()) {
      final bundled = File('$exeDir/chronos_proxy');
      if (bundled.existsSync() && bundled.lengthSync() > 0) return bundled.path;
    }
    final root = ExtensionPackager.findProjectRoot();
    final home = Platform.environment['HOME'] ?? '/tmp';

    final buildCandidates = <String>[
      '$exeDir/chronos_proxy',
      if (root != null) '$root/rust/target/release/chronos_proxy',
      if (root != null) '$root/rust/target/debug/chronos_proxy',
    ];
    File? newest;
    DateTime? newestMtime;
    for (final path in buildCandidates) {
      final f = File(path);
      if (!f.existsSync() || f.lengthSync() <= 0) continue;
      final mtime = f.lastModifiedSync();
      if (newest == null || newestMtime == null || mtime.isAfter(newestMtime)) {
        newest = f;
        newestMtime = mtime;
      }
    }
    if (newest != null) {
      return newest.path;
    }

    final installed = File('$home/.local/share/${ChronosProfile.dataDirName}/bin/chronos_proxy');
    if (installed.existsSync() && installed.lengthSync() > 0) {
      return installed.path;
    }
    return null;
  }

  /// Checks whether the local Chronos HTTP API daemon (`127.0.0.1:4545`) responds cleanly.
  static Future<bool> isApiDaemonHealthy({int? port}) async {
    final p = port ?? ChronosProfile.apiPort;
    final client = HttpClient()..connectionTimeout = const Duration(milliseconds: 350);
    try {
      final req = await client
          .get('127.0.0.1', p, '/api/ping')
          .timeout(const Duration(milliseconds: 500));
      final res = await req.close().timeout(const Duration(milliseconds: 500));
      if (res.statusCode != 200) return false;
      final body = await utf8.decoder.bind(res).join().timeout(const Duration(milliseconds: 500));
      final decoded = jsonDecode(body);
      return decoded is Map && decoded['pong'] == true;
    } catch (_) {
      return false;
    } finally {
      client.close(force: true);
    }
  }

  static Future<bool> _areFilesIdentical(File a, File b) async {
    if (!a.existsSync() || !b.existsSync()) return false;
    if (a.lengthSync() != b.lengthSync()) return false;
    final bytesA = await a.readAsBytes();
    final bytesB = await b.readAsBytes();
    if (bytesA.length != bytesB.length) return false;
    for (int i = 0; i < bytesA.length; i++) {
      if (bytesA[i] != bytesB[i]) return false;
    }
    return true;
  }

  /// Copies the image AI model (same as the extension's) next to the daemon, which
  /// uses it for the whole-screen +18 detector.
  static void _installNsfwModel(String home) {
    try {
      final root = ExtensionPackager.findProjectRoot();
      if (root == null) return;
      final src = Directory('$root/chronos_extension/vendor/nsfw_model');
      if (!src.existsSync()) return;
      final dst = Directory('$home/.local/share/${ChronosProfile.dataDirName}/model');
      dst.createSync(recursive: true);
      for (final f in src.listSync().whereType<File>()) {
        final name = f.uri.pathSegments.last;
        final out = File('${dst.path}/$name');
        if (out.existsSync() && out.lengthSync() == f.lengthSync()) continue;
        f.copySync('${out.path}.tmp');
        File('${out.path}.tmp').renameSync(out.path);
      }
    } catch (_) {}
  }

  /// Ensures `chronos_proxy` is installed under `~/.local/share/chronos/bin/` and running
  /// as a persistent `systemd --user` service (with detached process fallback).
  static Future<bool> ensureBackgroundDaemonRunning({
    required String dbPath,
    String? homeOverride,
  }) async {
    if (Platform.environment.containsKey('FLUTTER_TEST')) {
      return false;
    }
    _lastDbPath = dbPath;

    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    _installNsfwModel(home);
    final prepared = await prepareDaemonServiceFiles(
      dbPath: dbPath,
      homeOverride: home,
    );
    if (prepared.proxyExePath.isEmpty) {
      return await isApiDaemonHealthy();
    }
    final caDir = '$home/.local/share/chronos/ca';
    final binaryUpdated = prepared.binaryUpdated;
    final unitChanged = prepared.unitChanged;

    try {
      final systemctlCheck = await Process.run('systemctl', ['--user', 'is-active', serviceName]);
      final isActive = systemctlCheck.exitCode == 0 &&
          systemctlCheck.stdout.toString().trim() == 'active';

      if (unitChanged) {
        await Process.run('systemctl', ['--user', 'daemon-reload']);
      }
      if (!isActive) {
        // Dev daemon runs only while developing: started, never enabled at login.
        await Process.run('systemctl', ['--user', ChronosProfile.isDev ? 'start' : 'enable', if (!ChronosProfile.isDev) '--now', serviceName]);
      } else if (binaryUpdated || unitChanged) {
        await Process.run('systemctl', ['--user', 'restart', serviceName]);
      }

      for (int i = 0; i < 15; i++) {
        if (await isApiDaemonHealthy()) return true;
        await Future.delayed(const Duration(milliseconds: 100));
      }
    } catch (_) {}

    // Fallback when systemd user session isn't active: spawn detached if port 4545 is free.
    if (!await isApiDaemonHealthy()) {
      try {
        await Process.start(
          prepared.proxyExePath,
          ['--db', dbPath, '--ca-dir', caDir],
          environment: ChronosProfile.isDev
              ? {
                  'CHRONOS_PROFILE': 'dev',
                  if (ChronosProfile.qaTimescale > 1)
                    'CHRONOS_QA_TIMESCALE': '${ChronosProfile.qaTimescale}',
                }
              : null,
          mode: ProcessStartMode.detached,
        );
        for (int i = 0; i < 15; i++) {
          if (await isApiDaemonHealthy()) return true;
          await Future.delayed(const Duration(milliseconds: 100));
        }
      } catch (_) {}
    }

    return await isApiDaemonHealthy();
  }
}

/// App-wide SSE listener for `/api/events` on the local daemon (`chronos_proxy`).
///
/// Notifies listeners via [revision] whenever the pill, another client, or the
/// daemon mutates shared SQLite state so the app updates without restarting.
class ChronosDaemonEvents {
  ChronosDaemonEvents._();
  static final ChronosDaemonEvents instance = ChronosDaemonEvents._();

  @visibleForTesting
  ChronosDaemonEvents.forTesting();

  final ValueNotifier<int> revision = ValueNotifier<int>(0);

  HttpClient? _client;
  StreamSubscription<String>? _sub;
  Timer? _reconnectTimer;
  Uri? _overrideUri;
  Future<Stream<String>> Function()? _lineStreamOverride;
  bool _running = false;
  bool _seenFirstEvent = false;
  int? _lastStateRevision;
  int _generation = 0;
  Map<String, dynamic>? _lastSsePayload;
  String? _pendingLocalUiStyle;
  String? _pendingLocalThemeMode;

  /// Connects to `/api/events` and reconnects on drop.
  ///
  /// Skipped automatically under `FLUTTER_TEST` unless [eventsUriOverride] or
  /// [lineStreamOverride] is supplied (for SSE tests).
  void start({
    Uri? eventsUriOverride,
    @visibleForTesting Future<Stream<String>> Function()? lineStreamOverride,
  }) {
    if (eventsUriOverride == null &&
        lineStreamOverride == null &&
        Platform.environment.containsKey('FLUTTER_TEST')) {
      return;
    }
    _overrideUri = eventsUriOverride;
    _lineStreamOverride = lineStreamOverride;
    if (_running) return;
    _running = true;
    _connect();
  }

  /// Triggers listeners as if a remote daemon event arrived (also useful in tests).
  void notifyExternalChange() {
    revision.value = revision.value + 1;
  }

  /// Notifies listeners once when an in-process Rust stream observes a new [stateRevision].
  void noteExternalRevision(int rev) {
    if (_lastStateRevision == rev) return;
    _lastStateRevision = rev;
    notifyExternalChange();
  }

  /// Records a local appearance write from the app so the resulting daemon SSE
  /// echo does not trigger redundant full-app reloads.
  void noteLocalAppearanceWrite({String? uiStyle, String? themeMode}) {
    if (uiStyle != null) _pendingLocalUiStyle = uiStyle;
    if (themeMode != null) _pendingLocalThemeMode = themeMode;
  }

  static bool _jsonEquals(Object? a, Object? b) {
    if (identical(a, b)) return true;
    if (a is Map && b is Map) {
      if (a.length != b.length) return false;
      for (final key in a.keys) {
        if (!b.containsKey(key) || !_jsonEquals(a[key], b[key])) return false;
      }
      return true;
    }
    if (a is List && b is List) {
      if (a.length != b.length) return false;
      for (var i = 0; i < a.length; i++) {
        if (!_jsonEquals(a[i], b[i])) return false;
      }
      return true;
    }
    return a == b;
  }

  bool _consumeIfSelfAppearanceEcho(Map<String, dynamic> decoded) {
    final prev = _lastSsePayload;
    if (prev == null) return false;
    if (!decoded.containsKey('uiStyle') || !decoded.containsKey('themeMode')) {
      return false;
    }
    if (_pendingLocalUiStyle == null && _pendingLocalThemeMode == null) {
      return false;
    }
    const ignoredKeys = {'revision', 'stateRevision', 'uiStyle', 'themeMode'};
    final keys = <String>{...prev.keys, ...decoded.keys};
    for (final k in keys) {
      if (ignoredKeys.contains(k)) continue;
      if (!_jsonEquals(prev[k], decoded[k])) return false;
    }
    final uiChanged = decoded['uiStyle'] != prev['uiStyle'];
    final modeChanged = decoded['themeMode'] != prev['themeMode'];
    if (uiChanged && decoded['uiStyle'] != _pendingLocalUiStyle) return false;
    if (modeChanged && decoded['themeMode'] != _pendingLocalThemeMode) return false;
    if (uiChanged) _pendingLocalUiStyle = null;
    if (modeChanged) _pendingLocalThemeMode = null;
    return true;
  }

  void _connect() {
    if (!_running) return;
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    _sub?.cancel();
    _sub = null;
    _client?.close(force: true);

    final gen = ++_generation;
    if (_lineStreamOverride != null) {
      () async {
        try {
          final lines = await _lineStreamOverride!();
          if (!_running || gen != _generation) return;
          _listenLines(lines, gen);
        } catch (_) {
          _scheduleReconnect(gen);
        }
      }();
      return;
    }

    final client = HttpClient();
    _client = client;
    final uri = _overrideUri ?? Uri.parse('${ChronosProfile.apiBase}/api/events');

    () async {
      try {
        final req = await client.getUrl(uri);
        final res = await req.close();
        if (!_running || gen != _generation || res.statusCode != 200) {
          client.close(force: true);
          if (_running && gen == _generation) _scheduleReconnect(gen);
          return;
        }
        _listenLines(res.transform(utf8.decoder).transform(const LineSplitter()), gen);
      } catch (_) {
        _scheduleReconnect(gen);
      }
    }();
  }

  void _listenLines(Stream<String> lines, int gen) {
    var seenInitOnConn = false;
    _sub = lines.listen(
      (line) {
        if (!_running || gen != _generation) return;
        if (!line.startsWith('data:')) return;
        final raw = line.substring(5).trim();
        int? rev;
        Map<String, dynamic>? decodedMap;
        if (raw.isNotEmpty) {
          try {
            final decoded = jsonDecode(raw);
            if (decoded is Map) {
              decodedMap = Map<String, dynamic>.from(decoded);
              if (decoded['stateRevision'] is num) {
                rev = (decoded['stateRevision'] as num).toInt();
              }
            }
          } catch (_) {}
        }
        if (!seenInitOnConn) {
          seenInitOnConn = true;
          final firstEver = !_seenFirstEvent;
          _seenFirstEvent = true;
          final changedAcrossReconnect =
              !firstEver && rev != null && _lastStateRevision != null && rev != _lastStateRevision;
          if (rev != null) _lastStateRevision = rev;
          if (decodedMap != null) _lastSsePayload = decodedMap;
          if (changedAcrossReconnect) {
            notifyExternalChange();
          }
          return;
        }
        if (rev != null) _lastStateRevision = rev;
        if (decodedMap != null) {
          final isSelfEcho = _consumeIfSelfAppearanceEcho(decodedMap);
          _lastSsePayload = decodedMap;
          if (isSelfEcho) return;
        }
        notifyExternalChange();
      },
      onError: (_) => _scheduleReconnect(gen),
      onDone: () => _scheduleReconnect(gen),
      cancelOnError: true,
    );
  }

  void _scheduleReconnect(int gen) {
    if (!_running || gen != _generation) return;
    _client?.close(force: true);
    _client = null;
    _sub = null;
    _reconnectTimer?.cancel();
    _reconnectTimer = Timer(const Duration(seconds: 3), () {
      if (_running && gen == _generation) {
        _connect();
      }
    });
  }

  Future<void> stop() async {
    _running = false;
    _generation++;
    _seenFirstEvent = false;
    _lastStateRevision = null;
    _lastSsePayload = null;
    _pendingLocalUiStyle = null;
    _pendingLocalThemeMode = null;
    _overrideUri = null;
    _lineStreamOverride = null;
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    await _sub?.cancel();
    _sub = null;
    _client?.close(force: true);
    _client = null;
  }
}
