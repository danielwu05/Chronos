import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'package:flutter/foundation.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:chronos_app/services/locked_time_format.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/services/self_guard.dart';
import 'adult_domain_list.dart';
import 'app_profile.dart';
import 'browser_extension_guard.dart';
import 'browser_extension_installer.dart';
import 'extension_packager.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/pomodoro.dart';
import 'package:chronos_app/src/rust/api/simple.dart' hide formatLockedTs, lockedDayStartUtc;
import 'package:chronos_app/src/rust/api/simple.dart' as rust_simple
    show recordExtensionInternalTab;
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/api/youtube.dart';

class WebBlockServer {
  static HttpServer? _server;
  static int _port = 4545;
  static bool _isRunning = false;
  static Timer? _retryTimer;
  static bool _notifiedPortBusy = false;
  static final ValueNotifier<bool> portBusyNotifier = ValueNotifier<bool>(false);
  static bool get portBusy => portBusyNotifier.value;

  @visibleForTesting
  static Future<void> Function(int port)? notifyPortBusyForTest;

  @visibleForTesting
  static Future<bool> Function(int port)? isDaemonHealthyForTest;

  @visibleForTesting
  static void setPortBusyForTest(bool busy, {int? port}) {
    if (port != null) _port = port;
    portBusyNotifier.value = busy;
  }
  static String? _authToken;
  static bool _requireAuth = Platform.isAndroid;
  /// BP-6-W: o Android registra tentativas no serviço nativo; a /blocked do Dart só conta no desktop (Windows).
  static bool _androidServer = Platform.isAndroid;
  static final StreamController<int> _sseController =
      StreamController<int>.broadcast();
  static final Map<String, ({int grantedAt, int until, Duration uptime})> _breathGraces = {};
  static const Duration _reinstallCooldown = Duration(seconds: 10);
  static final Map<String, DateTime> _lastExtensionReinstallAt = {};
  static const int _navTimelineMaxBytes = 256 * 1024;

  @visibleForTesting
  static String? navTimelineDataDirForTest;

  @visibleForTesting
  static DateTime Function()? reinstallNowForTest;

  @visibleForTesting
  static Future<void> Function(String family)? openReinstallForBrowserForTest;

  @visibleForTesting
  static void resetReinstallRateLimitForTest() => _lastExtensionReinstallAt.clear();

  @visibleForTesting
  static DateTime Function()? nowForTest;

  /// Tempo ligado (não segue a hora do sistema), só para testes.
  @visibleForTesting
  static Duration Function()? uptimeForTest;

  static DateTime _now() => (nowForTest ?? DateTime.now)();

  static final Stopwatch _uptime = Stopwatch()..start();
  static Duration _uptimeNow() => uptimeForTest?.call() ?? _uptime.elapsed;

  static const int _breathGraceSeconds = 600;

  /// Folga para ajustes pequenos do relógio; hora "no futuro" além disso = relógio atrasado.
  static const Duration _clockSkew = Duration(seconds: 5);

  static bool _isRecentContact(DateTime at) {
    final age = _now().difference(at);
    return age >= -_clockSkew && age < const Duration(seconds: 60);
  }

  /// Regra parada hoje (dia inativo ou liberada). O motor (`evaluate_rule_block_resolved`) bloqueia
  /// toda regra ativa sem tempo, então 0 s sem bloqueio só acontece nesse caso.
  static bool _isIdleRule(SiteStatusDto s) => !s.isBlocked && s.remainingSeconds <= 0;

  static int? _getBreathGrace(String entityId) {
    if (entityId.isEmpty) return null;
    final grace = _breathGraces[entityId.toLowerCase()];
    if (grace == null) return null;
    final now = _now().toUtc().millisecondsSinceEpoch ~/ 1000;
    // Atrasar a hora do sistema não estica a folga: o tempo ligado também conta.
    if (now >= grace.until ||
        now < grace.grantedAt - _clockSkew.inSeconds ||
        (_uptimeNow() - grace.uptime).inSeconds >= _breathGraceSeconds) {
      _breathGraces.remove(entityId.toLowerCase());
      return null;
    }
    return grace.until;
  }

  static int get port => _port;
  static bool get isRunning => _isRunning;
  static String? get authToken => _authToken;
  static bool get requireAuth => _requireAuth;

  static DateTime? _lastExtensionContact;
  static bool? _testExtensionConnectedOverride;
  static final Map<String, DateTime> _connectedBrowsers = {};
  static final Map<String, bool> _incognitoAllowedByBrowser = {};
  static const Duration internalTabMaxAge = Duration(seconds: 10);
  static final Map<String, ({String browser, bool isInternal, DateTime reportedAt})>
      _internalTabByReporter = {};
  static final StreamController<String> _internalTabController =
      StreamController<String>.broadcast();

  /// Fires with the canonical browser key whenever a browser's internal-tab state flips.
  static Stream<String> get internalTabChanged => _internalTabController.stream;

  /// Returns the timestamp of the last heartbeat or API call from a browser extension.
  static DateTime? get lastExtensionContact => _lastExtensionContact;

  /// Returns true if an extension contacted the local server in the last 60 seconds.
  static bool get isExtensionConnected {
    if (_testExtensionConnectedOverride != null) {
      return _testExtensionConnectedOverride!;
    }
    if (_lastExtensionContact == null) return false;
    return _isRecentContact(_lastExtensionContact!);
  }

  /// Returns true if the extension for [browser] (`edge`, `chrome`, `firefox`, etc.)
  /// sent a heartbeat in the last 60 seconds.
  static bool isBrowserExtensionConnected(String browser) {
    final key = browser.trim().toLowerCase();
    if (key.isEmpty) return false;
    final at = _connectedBrowsers[key];
    if (at == null) return false;
    return _isRecentContact(at);
  }

  /// Records an active contact/heartbeat from a connected browser extension.
  static void recordExtensionContact({String browser = '', String version = ''}) {
    final now = _now();
    _lastExtensionContact = now;
    final cleanBrowser = browser.trim().toLowerCase();
    if (cleanBrowser.isNotEmpty) {
      _connectedBrowsers[cleanBrowser] = now;
      try {
        recordExtensionHeartbeat(browser: cleanBrowser, version: version.trim());
      } catch (_) {}
    }
  }

  /// Snapshot of last heartbeat timestamps keyed by browser family.
  /// Contacts dated in the future (system clock set back) are left out.
  static Map<String, DateTime> connectedBrowserTimestamps() {
    final latest = _now().add(_clockSkew);
    return Map<String, DateTime>.unmodifiable({
      for (final e in _connectedBrowsers.entries)
        if (!e.value.isAfter(latest)) e.key: e.value,
    });
  }

  /// Snapshot of incognito permission status keyed by browser family.
  static Map<String, bool> incognitoAllowedByBrowser() =>
      Map<String, bool>.unmodifiable(_incognitoAllowedByBrowser);

  /// Records incognito permission status reported by a browser extension.
  static void recordExtensionIncognitoAccess({
    required String browser,
    required bool allowed,
    String reporter = '',
  }) {
    final cleanBrowser = browser.trim().toLowerCase();
    if (cleanBrowser.isEmpty) return;
    _incognitoAllowedByBrowser[cleanBrowser] = allowed;
    try {
      recordExtensionIncognitoHeartbeat(
        reporter: reporter.trim(),
        browser: cleanBrowser,
        allowed: allowed,
      );
    } catch (_) {}
  }

  /// Records whether the active tab in [browser] is an internal/uninjectable browser page.
  static void recordExtensionInternalTab({
    required String browser,
    required bool isInternal,
    String reporter = '',
    DateTime? now,
  }) {
    final cleanBrowser = browser.trim().toLowerCase();
    final cleanReporter = reporter.trim();
    if (cleanBrowser.isEmpty ||
        cleanBrowser.length > 24 ||
        cleanReporter.isEmpty ||
        cleanReporter.length > 24) {
      return;
    }
    final ts = now ?? DateTime.now();
    final wasActive = isBrowserInternalTabActive(cleanBrowser, now: ts);
    _internalTabByReporter.removeWhere(
      (_, entry) => ts.difference(entry.reportedAt) > const Duration(seconds: 60),
    );
    _internalTabByReporter['$cleanBrowser|$cleanReporter'] = (
      browser: cleanBrowser,
      isInternal: isInternal,
      reportedAt: ts,
    );
    final isActive = isBrowserInternalTabActive(cleanBrowser, now: ts);
    if (wasActive != isActive) {
      _internalTabController.add(cleanBrowser);
    }
    try {
      rust_simple.recordExtensionInternalTab(
        browser: cleanBrowser,
        reporter: cleanReporter,
        isInternal: isInternal,
      );
    } catch (_) {}
  }

  /// Returns true if any extension instance for [browser] reported an active internal tab
  /// within [maxAge] (default 10 seconds).
  static bool isBrowserInternalTabActive(
    String browser, {
    DateTime? now,
    Duration maxAge = internalTabMaxAge,
  }) {
    final key = browser.trim().toLowerCase();
    if (key.isEmpty) return false;
    final ts = now ?? DateTime.now();
    return _internalTabByReporter.values.any((entry) {
      if (entry.browser != key || !entry.isInternal) return false;
      final age = ts.difference(entry.reportedAt);
      return age >= const Duration(seconds: -5) && age <= maxAge;
    });
  }

  /// Sets a test override for [isExtensionConnected].
  static void setTestExtensionConnected(bool? connected) {
    _testExtensionConnectedOverride = connected;
  }

  @visibleForTesting
  static void clearConnectedBrowsersForTest() {
    _connectedBrowsers.clear();
    _incognitoAllowedByBrowser.clear();
    _internalTabByReporter.clear();
  }

  /// Generates a cryptographically random 256-bit hex token for local API auth.
  static String generateSecretToken() {
    final rng = Random.secure();
    final bytes = List<int>.generate(32, (_) => rng.nextInt(256));
    return bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
  }

  /// Configures local API token authentication (enforced by default on Android).
  static void configureAuth({String? token, bool? requireAuth, bool clearToken = false}) {
    if (requireAuth != null) {
      _requireAuth = requireAuth;
    }
    if (clearToken) {
      _authToken = null;
    } else if (token != null) {
      final trimmed = token.trim();
      _authToken = trimmed.isEmpty ? null : trimmed;
    }
  }

  /// FB-3: avisa ouvintes do app (ex.: Navegador focado) que os filtros/estado mudaram.
  static Stream<int> get filtersChanged => _sseController.stream;

  /// Dispara notificação imediata para clientes SSE e watchdog interno.
  static void nudgeObservers() {
    _filtersRevision++;
    if (!_sseController.isClosed) {
      _sseController.add(_filtersRevision);
    }
  }

  static Future<bool> start({
    int port = 4545,
    String? authToken,
    bool? requireAuth,
    Duration retryInterval = const Duration(seconds: 10),
    @visibleForTesting bool? isWindowsOverride,
    @visibleForTesting bool? isAndroidOverride,
    @visibleForTesting String? executablePathOverride,
    @visibleForTesting String? dataDirOverride,
  }) async {
    loadRegisteredChromeExtensionIds(dataDirOverride: dataDirOverride);
    final shouldAutoRegisterLegacyWin = !Platform.environment.containsKey('FLUTTER_TEST') ||
        isWindowsOverride != null ||
        executablePathOverride != null;
    if (shouldAutoRegisterLegacyWin) {
      registerLegacyWindowsExtensionIdIfNeeded(
        isWindowsOverride: isWindowsOverride,
        isAndroidOverride: isAndroidOverride,
        executablePathOverride: executablePathOverride,
        dataDirOverride: dataDirOverride,
      );
    }
    _requireAuth = requireAuth ?? (isAndroidOverride ?? Platform.isAndroid);
    _androidServer = isAndroidOverride ?? Platform.isAndroid;
    if (authToken != null) {
      final trimmed = authToken.trim();
      _authToken = trimmed.isEmpty ? null : trimmed;
    }
    if (_isRunning) return true;

    _retryTimer?.cancel();
    _retryTimer = null;

    if (await _tryBindOrConnect(port: port)) {
      portBusyNotifier.value = false;
      _notifiedPortBusy = false;
      return true;
    }

    _isRunning = false;
    _port = port;
    portBusyNotifier.value = true;
    if (!_notifiedPortBusy && !(isAndroidOverride ?? Platform.isAndroid)) {
      _notifiedPortBusy = true;
      if (notifyPortBusyForTest != null) {
        unawaited(notifyPortBusyForTest!(port));
      } else {
        unawaited(
          NotificationService().sendNotification(
            title: tr.chronosFocus,
            body: tr.portaOcupadaAviso(port),
            urgency: 'critical',
            expireTimeMs: 12000,
            bypassFocusSilence: true,
            tag: 'port_busy',
          ),
        );
      }
    }
    _scheduleRetry(port, retryInterval);
    return false;
  }

  static Future<bool> _tryBindOrConnect({required int port}) async {
    // If persistent chronos_proxy daemon already owns 127.0.0.1:4545, reuse it cleanly
    // instead of falling back to an unreachable ephemeral port.
    if (port == ChronosProfile.apiPort) {
      final healthy = isDaemonHealthyForTest != null
          ? await isDaemonHealthyForTest!(port)
          : await ChronosDaemonService.isApiDaemonHealthy(port: port);
      if (healthy) {
        _port = port;
        _isRunning = true;
        if (kDebugMode) {
          debugPrint('Chronos WebBlockServer conectado ao daemon persistente em http://127.0.0.1:$_port');
        }
        return true;
      }
    }

    try {
      _server = await HttpServer.bind(
        InternetAddress.loopbackIPv4,
        port,
        shared: true,
      );
      _port = _server!.port;
      _isRunning = true;
      if (kDebugMode) {
        debugPrint('Chronos WebBlockServer rodando em http://127.0.0.1:$_port');
      }

      _server!.listen(_handleRequest, onError: (e) {
        if (kDebugMode) {
          debugPrint('Erro no WebBlockServer: $e');
        }
      });
      return true;
    } catch (e) {
      if (kDebugMode) {
        debugPrint('Porta $port ocupada ao iniciar WebBlockServer: $e');
      }
      return false;
    }
  }

  static void _scheduleRetry(int port, Duration retryInterval) {
    _retryTimer?.cancel();
    _retryTimer = Timer(retryInterval, () async {
      if (_isRunning) {
        _retryTimer = null;
        return;
      }
      if (await _tryBindOrConnect(port: port)) {
        _retryTimer = null;
        portBusyNotifier.value = false;
        _notifiedPortBusy = false;
      } else if (!_isRunning) {
        _scheduleRetry(port, retryInterval);
      }
    });
  }

  static Future<void> stop() async {
    _retryTimer?.cancel();
    _retryTimer = null;
    _isRunning = false;
    portBusyNotifier.value = false;
    _notifiedPortBusy = false;
    await _server?.close(force: true);
    _server = null;
  }

  static const String chromeExtensionId = 'jmbcpjljbgjabggbblfajojeahficjgi';
  static const String registeredExtensionIdsFileName = 'registered_chrome_extension_ids.json';
  static final Set<String> _registeredChromeExtensionIds = <String>{};

  static bool isValidChromeExtensionId(String id) =>
      RegExp(r'^[a-p]{32}$').hasMatch(id.trim().toLowerCase());

  static String _registeredIdsFilePath(String dirPath) {
    final sep = dirPath.contains(r'\') && !dirPath.startsWith('/') ? r'\' : '/';
    final cleanDir = dirPath.replaceAll(RegExp(r'[\\/]+$'), '');
    return '$cleanDir$sep$registeredExtensionIdsFileName';
  }

  static void registerChromeExtensionId(String id, {String? dataDirOverride}) {
    final norm = id.trim().toLowerCase();
    if (!isValidChromeExtensionId(norm)) return;
    _registeredChromeExtensionIds.add(norm);
    final dirPath = dataDirOverride ??
        (Platform.environment.containsKey('FLUTTER_TEST') ? null : ChronosProfile.dataDir);
    if (dirPath == null || dirPath.isEmpty) return;
    try {
      final dir = Directory(dirPath);
      if (!dir.existsSync()) dir.createSync(recursive: true);
      final file = File(_registeredIdsFilePath(dirPath));
      final merged = <String>{norm};
      if (file.existsSync()) {
        try {
          final decoded = jsonDecode(file.readAsStringSync());
          if (decoded is List) {
            for (final item in decoded) {
              final s = item?.toString().trim().toLowerCase() ?? '';
              if (isValidChromeExtensionId(s)) merged.add(s);
            }
          }
        } catch (_) {}
      }
      file.writeAsStringSync(jsonEncode(merged.toList()..sort()), flush: true);
    } catch (_) {}
  }

  /// Registers the legacy Windows `<exeDir>\data\chronos_assets\chronos_extension`
  /// unpacked ID (SHA-256 of exact UTF-16LE path) so pre-key Windows installs keep
  /// working after an app upgrade without injecting `"key"` into the old assets dir.
  static String? registerLegacyWindowsExtensionIdIfNeeded({
    bool? isWindowsOverride,
    bool? isAndroidOverride,
    String? executablePathOverride,
    String? dataDirOverride,
  }) {
    final isWin = isWindowsOverride ?? Platform.isWindows;
    final isAnd = isAndroidOverride ?? Platform.isAndroid;
    if (!isWin || isAnd) return null;
    final legacyDir = ExtensionPackager.resolveLegacyWindowsAssetsExtensionDir(
      executablePathOverride: executablePathOverride,
    );
    if (legacyDir == null || legacyDir.isEmpty) return null;
    final legacyId = ExtensionPackager.extensionIdFromWindowsPath(legacyDir);
    if (legacyId == null) return null;
    registerChromeExtensionId(legacyId, dataDirOverride: dataDirOverride);
    return legacyId;
  }

  static void loadRegisteredChromeExtensionIds({String? dataDirOverride}) {
    final dirPath = dataDirOverride ??
        (Platform.environment.containsKey('FLUTTER_TEST') ? null : ChronosProfile.dataDir);
    if (dirPath == null || dirPath.isEmpty) return;
    try {
      final file = File(_registeredIdsFilePath(dirPath));
      if (!file.existsSync()) return;
      final decoded = jsonDecode(file.readAsStringSync());
      if (decoded is List) {
        for (final item in decoded) {
          final s = item?.toString().trim().toLowerCase() ?? '';
          if (isValidChromeExtensionId(s)) {
            _registeredChromeExtensionIds.add(s);
          }
        }
      }
    } catch (_) {}
  }

  /// Clears in-memory registered extension IDs and deletes any persisted
  /// `registered_chrome_extension_ids.json` from [dataDirOverride] (used when
  /// migrating Linux installations to the fixed CRX extension ID).
  static void clearRegisteredChromeExtensionIds({String? dataDirOverride}) {
    _registeredChromeExtensionIds.clear();
    final dirPath = dataDirOverride ??
        (Platform.environment.containsKey('FLUTTER_TEST') ? null : ChronosProfile.dataDir);
    if (dirPath == null || dirPath.isEmpty) return;
    try {
      final file = File(_registeredIdsFilePath(dirPath));
      if (file.existsSync()) {
        file.deleteSync();
      }
    } catch (_) {}
  }

  @visibleForTesting
  static void clearRegisteredChromeExtensionIdsForTest() {
    _registeredChromeExtensionIds.clear();
  }

  static ({bool allowed, String? origin}) _checkOrigin(HttpRequest request, int serverPort) {
    final origins = request.headers['origin'];
    if (origins == null || origins.isEmpty) {
      return (allowed: true, origin: null);
    }
    if (origins.length > 1) {
      return (allowed: false, origin: null);
    }
    final trimmed = origins.first.trim();
    if (!_isAllowedOrigin(trimmed, serverPort)) {
      return (allowed: false, origin: null);
    }
    return (allowed: true, origin: trimmed);
  }

  @visibleForTesting
  static bool routeRequiresOrigin(String path) =>
      path == '/api/breath/start' ||
      path == '/api/breath/complete' ||
      path == '/api/breath/give-up' ||
      path == '/api/emergency-token' ||
      path.startsWith('/api/token/');

  static bool _isAllowedOrigin(String origin, int serverPort) {
    if (origin.isEmpty) return false;
    final lower = origin.toLowerCase();
    const chromePrefix = 'chrome-extension://';
    if (lower.startsWith(chromePrefix)) {
      final host = lower.substring(chromePrefix.length);
      return host == chromeExtensionId ||
          host == ExtensionPackager.expectedChromeExtensionId ||
          _registeredChromeExtensionIds.contains(host);
    }
    if (lower.startsWith('moz-extension://')) {
      final host = origin.substring('moz-extension://'.length);
      if (host.isEmpty) return false;
      return RegExp(r'^[A-Za-z0-9_-]+$').hasMatch(host);
    }
    return lower == 'http://127.0.0.1:$serverPort';
  }

  static void _addCorsHeaders(HttpResponse res, String? allowedOrigin) {
    if (allowedOrigin != null) {
      res.headers.set('Access-Control-Allow-Origin', allowedOrigin);
      res.headers.set('Vary', 'Origin');
    }
    res.headers.set('Access-Control-Allow-Methods', 'GET, POST, OPTIONS');
    res.headers.set('Access-Control-Allow-Headers', 'Content-Type, Authorization, X-Chronos-Token');
  }

  static bool _isAuthorized(HttpRequest request) {
    final expected = _authToken;
    if (expected == null || expected.isEmpty) return false;
    final authHeader = request.headers.value(HttpHeaders.authorizationHeader)?.trim() ?? '';
    var candidate = '';
    if (authHeader.length > 7 && authHeader.substring(0, 7).toLowerCase() == 'bearer ') {
      candidate = authHeader.substring(7).trim();
    } else {
      final headerToken = request.headers.value('x-chronos-token')?.trim() ?? '';
      if (headerToken.isNotEmpty) {
        candidate = headerToken;
      }
    }
    return _constantTimeEquals(candidate, expected);
  }

  static bool _isReadOnlyBlockedPageRequest(HttpRequest request) {
    final path = request.uri.path;
    if (request.method == 'GET' && path == '/extension/reinstall') return true;
    if (request.method != 'GET' && request.method != 'HEAD') return false;
    return path == '/' ||
        path == '/blocked' ||
        path == '/blocked.html' ||
        path == '/blocked/state' ||
        path == '/neutral';
  }

  static bool _constantTimeEquals(String a, String b) {
    final aBytes = utf8.encode(a);
    final bBytes = utf8.encode(b);
    if (aBytes.length != bBytes.length || aBytes.isEmpty) return false;
    var diff = 0;
    for (var i = 0; i < aBytes.length; i++) {
      diff |= aBytes[i] ^ bBytes[i];
    }
    return diff == 0;
  }

  static Future<void> _handleRequest(HttpRequest request) async {
    final res = request.response;
    final path = request.uri.path;
    final originCheck = _checkOrigin(request, _port);

    if (request.method == 'OPTIONS') {
      if (!originCheck.allowed) {
        res.statusCode = HttpStatus.forbidden;
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'success': false, 'error': 'forbidden origin'}));
        await res.close();
        return;
      }
      _addCorsHeaders(res, originCheck.origin);
      res.statusCode = HttpStatus.noContent;
      await res.close();
      return;
    }

    if (path.startsWith('/api/')) {
      // CA-1 W: paridade com o Rust (local_api.rs route_requires_origin): sem Origin confiável, nada que libere tempo.
      if (!_androidServer && !_requireAuth && originCheck.origin == null && routeRequiresOrigin(path)) {
        res.statusCode = HttpStatus.forbidden;
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'success': false, 'error': 'origin required'}));
        await res.close();
        return;
      }
      if (!originCheck.allowed) {
        res.statusCode = HttpStatus.forbidden;
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'success': false, 'error': 'forbidden origin'}));
        await res.close();
        return;
      }
      _addCorsHeaders(res, originCheck.origin);
    }

    if (_requireAuth && !_isReadOnlyBlockedPageRequest(request) && !_isAuthorized(request)) {
      res.statusCode = HttpStatus.unauthorized;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'error': 'unauthorized'}));
      await res.close();
      return;
    }

    // `/api/ping` é o vigia do Guard (Windows) e o próprio app; a extensão nunca o usa.
    if (path.startsWith('/api/') && !path.startsWith('/api/pill/') && path != '/api/ping') {
      recordExtensionContact();
    }

    try {
      if (path == '/api/status') {
        await _handleApiStatus(request, res);
      } else if (path == '/api/focus-filters') {
        await _handleFocusFilters(request, res);
      } else if (path == '/api/language') {
        await _handleLanguage(request, res);
      } else if (path == '/api/pill/settings') {
        await _handlePillSettings(request, res);
      } else if (path == '/api/pill/app-visible') {
        await _handlePillAppVisible(request, res);
      } else if (path == '/api/events') {
        await _handleEvents(res);
      } else if (path == '/api/nudge') {
        nudgeObservers();
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({
          'success': true,
          'stateRevision': _filtersRevision,
          'timestamp': DateTime.now().millisecondsSinceEpoch,
        }));
        await res.close();
      } else if (path == '/api/launchers/resolve') {
        await _handleLaunchersResolve(request, res);
      } else if (path == '/api/launchers/tags') {
        await _handleLaunchersTags(request, res);
      } else if (path == '/api/launchers/autocomplete') {
        await _handleLaunchersAutocomplete(request, res);
      } else if (path == '/api/check') {
        await _handleApiCheck(request, res);
      } else if (path == '/api/emergency-token' && request.method == 'POST') {
        await _handleEmergencyToken(request, res);
      } else if (path == '/api/youtube/types') {
        await _handleYoutubeTypes(res);
      } else if (path == '/api/youtube/classify') {
        await _handleYoutubeClassify(request, res);
      } else if (path == '/api/breath/start') {
        await _handleBreathStart(request, res);
      } else if (path == '/api/breath/complete') {
        await _handleBreathComplete(request, res);
      } else if (path == '/api/breath/give-up') {
        await _handleBreathGiveUp(request, res);
      } else if (path == '/api/attempt') {
        await _handleAttempt(request, res);
      } else if (path == '/api/ext/diag') {
        await _handleExtDiag(request, res);
      } else if (path == '/api/debug/nav-timeline' && ChronosProfile.isDev) {
        await _handleDebugNavTimeline(request, res);
      } else if (path == '/api/adult/log') {
        await _handleAdultLog(request, res);
      } else if (path == '/proxy.pac') {
        await _handleProxyPac(res);
      } else if (path == '/neutral') {
        await _handleNeutralPage(res);
      } else if (path == '/extension/reinstall') {
        await _handleExtensionReinstall(request, res);
      } else if (path == '/blocked/state') {
        if (request.method != 'GET' && request.method != 'HEAD') {
          res.statusCode = HttpStatus.methodNotAllowed;
          res.headers.contentType = ContentType.json;
          res.write(jsonEncode({'error': 'method not allowed'}));
          await res.close();
          return;
        }
        await _handleBlockedState(request, res);
      } else if (path == '/' || path == '/blocked' || path == '/blocked.html') {
        await _handleBlockedPage(request, res);
      } else if (path == '/api/tab_closed') {
        _clearActiveBrowserTab();
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'success': true, 'timestamp': DateTime.now().millisecondsSinceEpoch}));
        await res.close();
      } else if (path == '/api/ping') {
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'pong': true, 'timestamp': DateTime.now().millisecondsSinceEpoch}));
        await res.close();
      } else {
        res.statusCode = HttpStatus.notFound;
        res.headers.contentType = ContentType.text;
        res.write('404 - Rota não encontrada no Chronos Server');
        await res.close();
      }
    } catch (e) {
      if (kDebugMode) debugPrint('Erro na requisição: $e');
      res.statusCode = HttpStatus.internalServerError;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'error': e.toString()}));
      await res.close();
    }
  }

  static File _activeTabFile() {
    if (Platform.isLinux) {
      return File('/tmp/chronos_active_tab.json');
    }
    return File(
      '${Directory.systemTemp.path}${Platform.pathSeparator}chronos_active_tab.json',
    );
  }

  static void _recordActiveBrowserTab(
    String url,
    String title, {
    String audibleUrl = '',
    String audibleTitle = '',
  }) {
    final cleanUrl = url.trim();
    final cleanAudible = audibleUrl.trim();
    if (cleanUrl.isEmpty && cleanAudible.isEmpty) {
      return;
    }
    try {
      final f = _activeTabFile();
      f.writeAsStringSync(jsonEncode({
        'url': cleanUrl.contains('127.0.0.1:$_port') ? '' : cleanUrl,
        'title': title.trim(),
        'audible_url': cleanAudible.contains('127.0.0.1:$_port') ? '' : cleanAudible,
        'audible_title': audibleTitle.trim(),
        'timestamp_ms': DateTime.now().millisecondsSinceEpoch,
      }));
    } catch (_) {}
  }

  static void _clearActiveBrowserTab() {
    try {
      final f = _activeTabFile();
      if (f.existsSync()) {
        f.deleteSync();
      }
    } catch (_) {}
  }

  /// Deterministic PAC file pointing browsers to the local selective proxy (127.0.0.1:4546).
  /// When Anti-Cheat is active, external traffic has no `; DIRECT` fallback (if the proxy is
  /// down, browsing stops until it returns); localhost/LAN and `/blocked` (4545) remain `DIRECT`.
  static String buildProxyPacContent({
    int proxyPort = 4546,
    bool antiCheatActive = false,
  }) {
    final proxyRule = antiCheatActive
        ? 'PROXY 127.0.0.1:$proxyPort'
        : 'PROXY 127.0.0.1:$proxyPort; DIRECT';
    return '''function FindProxyForURL(url, host) {
  if (isPlainHostName(host) ||
      shExpMatch(host, "127.*") ||
      shExpMatch(host, "10.*") ||
      shExpMatch(host, "192.168.*") ||
      host === "localhost" ||
      host === "::1") {
    return "DIRECT";
  }
  return "$proxyRule";
}
''';
  }

  static int _filtersRevision = 1;

  static const FocusFiltersDto _defaultFocusFilters = FocusFiltersDto(
    blockShorts: false,
    grayscaleMode: false,
    educationalOnly: false,
    blockFeed: false,
    blockComments: false,
    blockNotifications: false,
    ytBlockShorts: true,
    ytBlockPlayables: true,
    ytEducationalMode: false,
    ytBlockSidebar: false,
    ytBlockComments: false,
    ytShowOnlyEnabled: false,
    ytShowOnlyTypes: [],
    igBlockReels: true,
    igBlockFeed: false,
    igBlockComments: false,
    ttBlockFeed: true,
    rdBlockFeed: false,
    rdBlockComments: false,
    twBlockFeed: false,
    twBlockTrends: false,
    twBlockSensitive: false,
    rdBlockNsfw: false,
    liBlockFeed: false,
    globalGrayscale: false,
    globalBlockNotifications: false,
    hudAlpha: 0.94,
    hudHideToEye: true,
    hudScale: 1.0,
    launcherFilterEnabled: true,
    launcherBlockedTags: <String>[],
    launcherBlockedNames: <String>[],
  );

  static List<String> _parseStringListField(dynamic raw) {
    if (raw is! List) return <String>[];
    final out = <String>[];
    final seen = <String>{};
    for (final item in raw) {
      final cleaned = item?.toString().trim() ?? '';
      if (cleaned.isEmpty) continue;
      final norm = _normalizeLauncherText(cleaned);
      if (seen.add(norm)) {
        out.add(cleaned);
      }
    }
    return out;
  }

  static String _normalizeLauncherText(String input) {
    const accents = {
      'á': 'a', 'à': 'a', 'ã': 'a', 'â': 'a', 'ä': 'a',
      'é': 'e', 'è': 'e', 'ê': 'e', 'ë': 'e',
      'í': 'i', 'ì': 'i', 'î': 'i', 'ï': 'i',
      'ó': 'o', 'ò': 'o', 'õ': 'o', 'ô': 'o', 'ö': 'o',
      'ú': 'u', 'ù': 'u', 'û': 'u', 'ü': 'u',
      'ç': 'c', 'ñ': 'n',
    };
    final buf = StringBuffer();
    for (final ch in input.trim().toLowerCase().split('')) {
      buf.write(accents[ch] ?? ch);
    }
    return buf.toString();
  }

  static int? _extractSteamAppIdFromUrl(String url) {
    final candidates = <String>[url];
    if (url.contains('%')) {
      try {
        candidates.add(Uri.decodeComponent(url));
      } catch (_) {}
    }
    for (final c in candidates) {
      final m1 = RegExp(r'(?:^|/|[=?&])app/(\d+)', caseSensitive: false).firstMatch(c);
      if (m1 != null) return int.tryParse(m1.group(1)!);
      final m2 = RegExp(r'[?&]appid=(\d+)', caseSensitive: false).firstMatch(c);
      if (m2 != null) return int.tryParse(m2.group(1)!);
    }
    return null;
  }

  static bool _isUmbrellaAdultTag(String norm) =>
      norm == 'nsfw' ||
      norm == 'conteudo adulto' ||
      norm == 'adult only' ||
      norm == 'adulto' ||
      norm == 'adult' ||
      norm == '18+';

  static bool _isExplicitAdultTagCandidate(String norm) =>
      norm == 'hentai' ||
      norm == 'nsfw' ||
      norm == 'sexual content' ||
      norm == 'conteudo sexual' ||
      norm == 'nudity' ||
      norm == 'nudez' ||
      norm == 'sexual themes' ||
      norm == 'conteudo adulto' ||
      norm == 'adult only' ||
      norm == 'erotic' ||
      norm == 'eroge';

  static Map<String, dynamic> _filtersToMap(FocusFiltersDto f) => {
    'blockShorts': false,
    'grayscaleMode': f.globalGrayscale,
    'educationalOnly': false,
    'blockFeed': false,
    'blockComments': false,
    'blockNotifications': f.globalBlockNotifications,
    'ytBlockShorts': f.ytBlockShorts,
    'ytBlockPlayables': f.ytBlockPlayables,
    'ytEducationalMode': f.ytEducationalMode,
    'ytBlockSidebar': f.ytBlockSidebar,
    'ytBlockComments': f.ytBlockComments,
    'ytShowOnlyEnabled': f.ytShowOnlyEnabled,
    'ytShowOnlyTypes': f.ytShowOnlyTypes,
    'igBlockReels': f.igBlockReels,
    'igBlockFeed': f.igBlockFeed,
    'igBlockComments': f.igBlockComments,
    'ttBlockFeed': f.ttBlockFeed,
    'rdBlockFeed': f.rdBlockFeed,
    'rdBlockComments': f.rdBlockComments,
    'twBlockFeed': f.twBlockFeed,
    'twBlockTrends': f.twBlockTrends,
    'twBlockSensitive': f.twBlockSensitive,
    'rdBlockNsfw': f.rdBlockNsfw,
    'liBlockFeed': f.liBlockFeed,
    'globalGrayscale': f.globalGrayscale,
    'globalBlockNotifications': f.globalBlockNotifications,
    'hudAlpha': f.hudAlpha.clamp(0.15, 1.0),
    'hudHideToEye': f.hudHideToEye,
    'hudScale': (f.hudScale.isFinite ? f.hudScale : 1.0).clamp(0.70, 1.60),
    'launcherFilterEnabled': f.launcherFilterEnabled,
    'launcherBlockedTags': f.launcherBlockedTags,
    'launcherBlockedNames': f.launcherBlockedNames,
  };

  static String _computeFiltersRevision(
    FocusFiltersDto f, {
    bool antiCheatActive = false,
    String antiCheatMode = 'OFF',
  }) {
    final payload = jsonEncode(_filtersToMap(f));
    final acFlag = antiCheatActive ? 1 : 0;
    return '$_filtersRevision:$acFlag:$antiCheatMode:${payload.hashCode.toUnsigned(32)}';
  }

  static ({
    List<String> sites,
    List<Map<String, String>> apps,
    List<String> keywords,
  }) _parseGroupPatternDetails(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) {
      return (sites: <String>[], apps: <Map<String, String>>[], keywords: <String>[]);
    }
    if (trimmed.startsWith('{')) {
      try {
        final decoded = jsonDecode(trimmed);
        if (decoded is Map) {
          final sites = <String>[];
          final rawSites = decoded['sites'];
          if (rawSites is List) {
            for (final s in rawSites) {
              if (s is String && s.trim().isNotEmpty) {
                sites.add(s.trim());
              } else if (s is Map) {
                final v = (s['domain'] ?? s['url'] ?? s['name'] ?? '').toString().trim();
                if (v.isNotEmpty) sites.add(v);
              }
            }
          }
          final apps = <Map<String, String>>[];
          final rawApps = decoded['apps'];
          if (rawApps is List) {
            for (final a in rawApps) {
              if (a is String && a.trim().isNotEmpty) {
                apps.add({'name': a.trim(), 'exec': a.trim()});
              } else if (a is Map) {
                final n = (a['name'] ?? '').toString().trim();
                final e = (a['exec'] ?? n).toString().trim();
                if (n.isNotEmpty || e.isNotEmpty) {
                  apps.add({'name': n.isNotEmpty ? n : e, 'exec': e});
                }
              }
            }
          }
          final keywords = _parseStringListField(decoded['keywords']);
          return (sites: sites, apps: apps, keywords: keywords);
        }
      } catch (_) {}
    }
    final sites = trimmed
        .split(',')
        .map((e) => e.trim())
        .where((e) => e.isNotEmpty)
        .toList();
    return (sites: sites, apps: <Map<String, String>>[], keywords: <String>[]);
  }

  static Future<Map<String, dynamic>> _buildFocusEnvelope(FocusFiltersDto f) async {
    bool antiCheatActive = false;
    String antiCheatMode = 'OFF';
    try {
      final antiCheat = await getAntiCheatState();
      antiCheatActive = antiCheat.isActive;
      antiCheatMode = antiCheat.mode;
    } catch (_) {}
    String primaryLang = 'pt-BR';
    try {
      primaryLang = await getPrimaryLanguage();
    } catch (_) {}
    String themeMode = 'dark';
    try {
      themeMode = await getThemeMode();
    } catch (_) {}
    String uiStyle = '';
    try {
      uiStyle = await getUiStyle();
    } catch (_) {}
    final tagDisplayMap = <String, String>{};
    if (f.launcherBlockedTags.isNotEmpty) {
      try {
        final entries = await getTagDisplayMap(
          tags: f.launcherBlockedTags,
          lang: primaryLang,
        );
        for (final entry in entries) {
          tagDisplayMap[entry.canonicalEn] = entry.displayName;
        }
      } catch (_) {}
    }
    return {
      'revision': _computeFiltersRevision(
        f,
        antiCheatActive: antiCheatActive,
        antiCheatMode: antiCheatMode,
      ),
      'stateRevision': _filtersRevision,
      'antiCheatActive': antiCheatActive,
      'antiCheatMode': antiCheatMode,
      'primaryLanguage': primaryLang,
      'steamLanguage': primaryLang == 'en-US' ? 'english' : 'brazilian',
      'themeMode': themeMode,
      'uiStyle': uiStyle,
      'tagDisplayMap': tagDisplayMap,
      'focusFilters': _filtersToMap(f),
    };
  }

  static Future<void> _handleApiStatus(HttpRequest request, HttpResponse res) async {
    final browser = (request.uri.queryParameters['browser'] ?? '').trim().toLowerCase();
    final extVersion = (request.uri.queryParameters['ver'] ?? '').trim();
    final reporter = (request.uri.queryParameters['reporter'] ?? '').trim();
    final incognitoParam = request.uri.queryParameters['incognito'];
    if (browser.isNotEmpty) {
      recordExtensionContact(browser: browser, version: extVersion);
      if (incognitoParam == '0' || incognitoParam == '1') {
        recordExtensionIncognitoAccess(
          browser: browser,
          allowed: incognitoParam == '1',
          reporter: reporter,
        );
      }
      final internalTabParam = request.uri.queryParameters['internalTab'];
      if (internalTabParam != null) {
        final norm = internalTabParam.trim().toLowerCase();
        if (norm == '0' || norm == '1' || norm == 'true' || norm == 'false') {
          recordExtensionInternalTab(
            browser: browser,
            isInternal: norm == '1' || norm == 'true',
            reporter: reporter,
          );
        }
      }
    }
    final activeUrl = request.uri.queryParameters['activeUrl'] ?? '';
    final activeTitle = request.uri.queryParameters['activeTitle'] ?? '';
    final audibleUrl = request.uri.queryParameters['audibleUrl'] ?? '';
    final audibleTitle = request.uri.queryParameters['audibleTitle'] ?? '';
    if (activeUrl.isNotEmpty || audibleUrl.isNotEmpty) {
      _recordActiveBrowserTab(
        activeUrl,
        activeTitle,
        audibleUrl: audibleUrl,
        audibleTitle: audibleTitle,
      );
    } else {
      _clearActiveBrowserTab();
    }

    final sites = await getAllSiteRulesStatus();
    final pomo = sites.any((s) => s.isBlocked)
        ? await _pomodoroFocusState()
        : (active: false, endsAtUtc: null);
    final blockedCompletelyIds = pomo.active
        ? await _completelyBlockedRuleIds()
        : const <String>{};
    final list = sites.map((s) {
      final parsed = _parseGroupPatternDetails(s.pattern);
      final graceUntil = _getBreathGrace(s.entityId);
      final requiresBreath =
          !s.isBlocked && !_isIdleRule(s) && s.breathSeconds > 0 && graceUntil == null;
      final isFocusBlock = pomo.active &&
          s.isBlocked &&
          !blockedCompletelyIds.contains(s.entityId.toLowerCase());
      return {
        'entityId': s.entityId,
        'displayName': s.displayName,
        'targetType': s.targetType,
        'pattern': s.pattern,
        'groupSites': parsed.sites,
        'groupApps': parsed.apps,
        'groupKeywords': parsed.keywords,
        'dailyQuotaSeconds': s.dailyQuotaSeconds,
        'consumedSeconds': s.consumedSeconds,
        'remainingSeconds': s.remainingSeconds,
        'isBlocked': s.isBlocked,
        'counting': !s.isBlocked && s.consumedSeconds > 0,
        'emergencyTokensRemaining': s.emergencyTokensRemaining,
        'isWeekend': s.isWeekend,
        'weekendQuotaSeconds': s.weekendQuotaSeconds,
        'breathSeconds': s.breathSeconds,
        'breathGraceUntil': graceUntil,
        'requiresBreath': requiresBreath,
        if (isFocusBlock) 'blockReason': 'focus',
        if (isFocusBlock && pomo.endsAtUtc != null) 'focusEndsAt': pomo.endsAtUtc,
      };
    }).toList();

    FocusFiltersDto focusFilters;
    try {
      focusFilters = await getFocusFilters();
    } catch (_) {
      focusFilters = _defaultFocusFilters;
    }

    bool antiCheatActive = false;
    String antiCheatMode = 'OFF';
    try {
      final antiCheat = await getAntiCheatState();
      antiCheatActive = antiCheat.isActive;
      antiCheatMode = antiCheat.mode;
    } catch (_) {}

    Map<String, dynamic> adultFilterJson = const {
      'enabled': false,
      'safeSearch': false,
      'imageAi': false,
      'allowlist': <String>[],
    };
    try {
      final af = getAdultFilter();
      adultFilterJson = {
        'enabled': af.enabled,
        'safeSearch': af.enabled && af.safeSearch,
        'imageAi': af.enabled && af.imageAi,
        'allowlist': af.allowlist,
      };
    } catch (_) {}

    Map<String, dynamic> extUpdateJson = const {
      'latestVersion': '',
      'autoUpdate': false,
      'requestNonce': '',
      'firefoxLatestVersion': '',
    };
    try {
      final ext = getExtensionUpdateStatus();
      extUpdateJson = {
        'latestVersion': ext.latestVersion,
        'autoUpdate': ext.autoUpdate,
        'requestNonce': '',
        'firefoxLatestVersion': ext.firefoxLatestVersion,
      };
    } catch (_) {}

    final envelope = await _buildFocusEnvelope(focusFilters);
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({
      'online': true,
      'port': _port,
      'serverVersion': '1.2.0',
      ...envelope,
      'antiCheatActive': antiCheatActive,
      'antiCheatMode': antiCheatMode,
      'sites': list,
      'extensionUpdate': extUpdateJson,
      'adultFilter': adultFilterJson,
      'nowUtc': DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000,
    }));
    await res.close();
  }

  static Future<void> _handleProxyPac(HttpResponse res) async {
    bool acActive = false;
    try {
      acActive = (await getAntiCheatState()).isActive;
    } catch (_) {}
    res.headers.set('Content-Type', 'application/x-ns-proxy-autoconfig; charset=utf-8');
    res.headers.set('Cache-Control', 'no-store');
    res.write(buildProxyPacContent(antiCheatActive: acActive));
    await res.close();
  }

  static Future<void> _handleFocusFilters(HttpRequest request, HttpResponse res) async {
    if (request.method == 'GET') {
      FocusFiltersDto filters;
      try {
        filters = await getFocusFilters();
      } catch (_) {
        filters = _defaultFocusFilters;
      }
      final envelope = await _buildFocusEnvelope(filters);
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({
        'success': true,
        ...envelope,
      }));
      await res.close();
      return;
    }

    if (request.method == 'POST') {
      try {
        final bodyStr = await utf8.decoder.bind(request).join();
        final decoded = jsonDecode(bodyStr);
        if (decoded is Map<String, dynamic>) {
          final reqLang = decoded['primaryLanguage'] ?? decoded['language'];
          if (reqLang is String && reqLang.trim().isNotEmpty) {
            try {
              await setPrimaryLanguage(lang: reqLang.trim());
            } catch (_) {}
          }
          FocusFiltersDto current;
          try {
            current = await getFocusFilters();
          } catch (_) {
            current = _defaultFocusFilters;
          }
          final nextGrayscale = decoded['globalGrayscale'] is bool
              ? decoded['globalGrayscale'] as bool
              : (decoded['grayscaleMode'] is bool
                  ? decoded['grayscaleMode'] as bool
                  : current.globalGrayscale);
          final nextNotifications = decoded['globalBlockNotifications'] is bool
              ? decoded['globalBlockNotifications'] as bool
              : (decoded['blockNotifications'] is bool
                  ? decoded['blockNotifications'] as bool
                  : current.globalBlockNotifications);
          final nextHudAlpha = decoded['hudAlpha'] is num
              ? (decoded['hudAlpha'] as num).toDouble().clamp(0.15, 1.0)
              : current.hudAlpha;
          final nextHudHideToEye = decoded['hudHideToEye'] is bool
              ? decoded['hudHideToEye'] as bool
              : current.hudHideToEye;
          final nextHudScale = decoded['hudScale'] is num
              ? (decoded['hudScale'] as num).toDouble().clamp(0.70, 1.60)
              : (decoded['hud_scale'] is num
                  ? (decoded['hud_scale'] as num).toDouble().clamp(0.70, 1.60)
                  : current.hudScale);
          final nextLauncherEnabled = decoded['launcherFilterEnabled'] is bool
              ? decoded['launcherFilterEnabled'] as bool
              : (decoded['launcher_filter_enabled'] is bool
                  ? decoded['launcher_filter_enabled'] as bool
                  : current.launcherFilterEnabled);
          final nextLauncherTags = decoded.containsKey('launcherBlockedTags')
              ? _parseStringListField(decoded['launcherBlockedTags'])
              : (decoded.containsKey('launcher_blocked_tags')
                  ? _parseStringListField(decoded['launcher_blocked_tags'])
                  : current.launcherBlockedTags);
          final nextLauncherNames = decoded.containsKey('launcherBlockedNames')
              ? _parseStringListField(decoded['launcherBlockedNames'])
              : (decoded.containsKey('launcher_blocked_names')
                  ? _parseStringListField(decoded['launcher_blocked_names'])
                  : current.launcherBlockedNames);
          final updated = FocusFiltersDto(
            blockShorts: false,
            grayscaleMode: nextGrayscale,
            educationalOnly: false,
            blockFeed: false,
            blockComments: false,
            blockNotifications: nextNotifications,

            ytBlockShorts: decoded['ytBlockShorts'] is bool ? decoded['ytBlockShorts'] : current.ytBlockShorts,
            ytBlockPlayables: decoded['ytBlockPlayables'] is bool ? decoded['ytBlockPlayables'] : current.ytBlockPlayables,
            ytEducationalMode: decoded['ytEducationalMode'] is bool ? decoded['ytEducationalMode'] : current.ytEducationalMode,
            ytBlockSidebar: decoded['ytBlockSidebar'] is bool ? decoded['ytBlockSidebar'] : current.ytBlockSidebar,
            ytBlockComments: decoded['ytBlockComments'] is bool ? decoded['ytBlockComments'] : current.ytBlockComments,
            ytShowOnlyEnabled: decoded['ytShowOnlyEnabled'] is bool ? decoded['ytShowOnlyEnabled'] : current.ytShowOnlyEnabled,
            ytShowOnlyTypes: decoded['ytShowOnlyTypes'] is List
                ? _parseStringListField(decoded['ytShowOnlyTypes'])
                : current.ytShowOnlyTypes,

            igBlockReels: decoded['igBlockReels'] is bool ? decoded['igBlockReels'] : current.igBlockReels,
            igBlockFeed: decoded['igBlockFeed'] is bool ? decoded['igBlockFeed'] : current.igBlockFeed,
            igBlockComments: decoded['igBlockComments'] is bool ? decoded['igBlockComments'] : current.igBlockComments,

            ttBlockFeed: decoded['ttBlockFeed'] is bool ? decoded['ttBlockFeed'] : current.ttBlockFeed,

            rdBlockFeed: decoded['rdBlockFeed'] is bool ? decoded['rdBlockFeed'] : current.rdBlockFeed,
            rdBlockComments: decoded['rdBlockComments'] is bool ? decoded['rdBlockComments'] : current.rdBlockComments,

            twBlockFeed: decoded['twBlockFeed'] is bool ? decoded['twBlockFeed'] : current.twBlockFeed,
            twBlockTrends: decoded['twBlockTrends'] is bool ? decoded['twBlockTrends'] : current.twBlockTrends,
            twBlockSensitive:
                decoded['twBlockSensitive'] is bool ? decoded['twBlockSensitive'] : current.twBlockSensitive,
            rdBlockNsfw: decoded['rdBlockNsfw'] is bool ? decoded['rdBlockNsfw'] : current.rdBlockNsfw,

            liBlockFeed: decoded['liBlockFeed'] is bool ? decoded['liBlockFeed'] : current.liBlockFeed,

            globalGrayscale: nextGrayscale,
            globalBlockNotifications: nextNotifications,

            hudAlpha: nextHudAlpha,
            hudHideToEye: nextHudHideToEye,
            hudScale: nextHudScale,
            launcherFilterEnabled: nextLauncherEnabled,
            launcherBlockedTags: nextLauncherTags,
            launcherBlockedNames: nextLauncherNames,
          );
          final action = await setFocusFilters(filters: updated);
          FocusFiltersDto finalFilters = updated;
          bool antiCheatLocked = false;
          if (!action.success) {
            try {
              final ac = await getAntiCheatState();
              antiCheatLocked = ac.isActive;
              finalFilters = await getFocusFilters();
            } catch (_) {}
          } else {
            nudgeObservers();
          }
          if (antiCheatLocked) {
            res.statusCode = HttpStatus.forbidden;
          }
          final envelope = await _buildFocusEnvelope(finalFilters);
          res.headers.contentType = ContentType.json;
          res.write(jsonEncode({
            'success': action.success,
            'antiCheatLocked': antiCheatLocked,
            'message': action.message,
            ...envelope,
          }));
          await res.close();
          return;
        }
      } catch (err) {
        res.statusCode = HttpStatus.badRequest;
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'error': err.toString()}));
        await res.close();
        return;
      }
    }

    res.statusCode = HttpStatus.methodNotAllowed;
    await res.close();
  }

  static Future<void> _handleLanguage(HttpRequest request, HttpResponse res) async {
    if (request.method == 'POST') {
      try {
        final bodyStr = await utf8.decoder.bind(request).join();
        final decoded = jsonDecode(bodyStr);
        final reqLang = decoded is Map
            ? (decoded['primaryLanguage'] ?? decoded['language'] ?? 'pt-BR').toString()
            : 'pt-BR';
        final action = await setPrimaryLanguage(lang: reqLang);
        nudgeObservers();
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({
          'success': action.success,
          'primaryLanguage': action.message,
          'stateRevision': _filtersRevision,
        }));
      } catch (err) {
        res.statusCode = HttpStatus.badRequest;
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'success': false, 'error': err.toString()}));
      }
      await res.close();
      return;
    }
    String primaryLang = 'pt-BR';
    try {
      primaryLang = await getPrimaryLanguage();
    } catch (_) {}
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({
      'success': true,
      'primaryLanguage': primaryLang,
      'steamLanguage': primaryLang == 'en-US' ? 'english' : 'brazilian',
    }));
    await res.close();
  }

  static Future<void> _handlePillSettings(HttpRequest request, HttpResponse res) async {
    if (request.method != 'GET' && request.method != 'POST') {
      res.statusCode = HttpStatus.methodNotAllowed;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'error': 'Method Not Allowed'}));
      await res.close();
      return;
    }
    if (request.method == 'POST') {
      dynamic decoded;
      try {
        final bodyStr = await utf8.decoder.bind(request).join();
        decoded = jsonDecode(bodyStr);
      } catch (_) {
        decoded = null;
      }
      if (decoded is! Map) {
        res.statusCode = HttpStatus.badRequest;
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'success': false, 'error': 'Invalid JSON'}));
        await res.close();
        return;
      }
      var changed = false;
      final autoHideVal = decoded['autoHideFullscreen'] ?? decoded['auto_hide_fullscreen'];
      if (autoHideVal is bool) {
        final action = await setDesktopPillAutoHideFullscreen(enabled: autoHideVal);
        if (!action.success) {
          res.headers.contentType = ContentType.json;
          res.write(jsonEncode({
            'success': false,
            'message': action.message,
            'autoHideFullscreen': getDesktopPillAutoHideFullscreen(),
            'hideWhenAppOpen': getDesktopPillHideWhenAppOpen(),
          }));
          await res.close();
          return;
        }
        changed = true;
      }
      final hideAppVal = decoded['hideWhenAppOpen'] ?? decoded['hide_when_app_open'];
      if (hideAppVal is bool) {
        final action = await setDesktopPillHideWhenAppOpen(enabled: hideAppVal);
        if (!action.success) {
          res.headers.contentType = ContentType.json;
          res.write(jsonEncode({
            'success': false,
            'message': action.message,
            'autoHideFullscreen': getDesktopPillAutoHideFullscreen(),
            'hideWhenAppOpen': getDesktopPillHideWhenAppOpen(),
          }));
          await res.close();
          return;
        }
        changed = true;
      }
      if (changed) {
        nudgeObservers();
      }
    }
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({
      'success': true,
      'autoHideFullscreen': getDesktopPillAutoHideFullscreen(),
      'hideWhenAppOpen': getDesktopPillHideWhenAppOpen(),
    }));
    await res.close();
  }

  static Future<void> _handlePillAppVisible(HttpRequest request, HttpResponse res) async {
    if (request.method != 'POST') {
      res.statusCode = HttpStatus.methodNotAllowed;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'error': 'Method Not Allowed'}));
      await res.close();
      return;
    }
    dynamic decoded;
    try {
      final bodyStr = await utf8.decoder.bind(request).join();
      decoded = jsonDecode(bodyStr);
    } catch (_) {
      decoded = null;
    }
    if (decoded is! Map || decoded['visible'] is! bool) {
      res.statusCode = HttpStatus.badRequest;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'error': 'Invalid JSON'}));
      await res.close();
      return;
    }
    final visible = decoded['visible'] as bool;
    setDesktopPillAppVisible(visible: visible);
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({
      'success': true,
      'visible': visible,
    }));
    await res.close();
  }

  static Future<void> _handleEvents(HttpResponse res) async {
    res.bufferOutput = false;
    res.headers.set('Content-Type', 'text/event-stream; charset=utf-8');
    res.headers.set('Cache-Control', 'no-cache, no-store, must-revalidate');
    res.headers.set('Connection', 'keep-alive');

    Future<bool> emitUpdate() async {
      try {
        final f = await getFocusFilters();
        final envelope = await _buildFocusEnvelope(f);
        res.write('event: chronos_update\ndata: ${jsonEncode(envelope)}\n\n');
        await res.flush();
        return true;
      } catch (_) {
        return false;
      }
    }

    if (!await emitUpdate()) {
      try {
        await res.close();
      } catch (_) {}
      return;
    }

    final completer = Completer<void>();
    late final StreamSubscription<int> sub;
    late final Timer keepalive;
    void finish() {
      sub.cancel();
      keepalive.cancel();
      if (!completer.isCompleted) completer.complete();
    }

    sub = _sseController.stream.listen((_) async {
      if (!await emitUpdate()) finish();
    });
    keepalive = Timer.periodic(const Duration(seconds: 15), (_) async {
      try {
        res.write(': keepalive\n\n');
        await res.flush();
      } catch (_) {
        finish();
      }
    });
    unawaited(res.done.whenComplete(finish));
    await completer.future;
  }

  static Future<void> _handleLaunchersTags(HttpRequest request, HttpResponse res) async {
    final reqLang = request.uri.queryParameters['lang'];
    String primaryLang = reqLang?.trim().isNotEmpty == true ? reqLang!.trim() : 'pt-BR';
    if (reqLang == null || reqLang.trim().isEmpty) {
      try {
        primaryLang = await getPrimaryLanguage();
      } catch (_) {}
    }
    List<SteamTagSuggestionDto> items = const <SteamTagSuggestionDto>[];
    try {
      items = await getPopularSteamTagsLocalized(lang: primaryLang);
    } catch (_) {}
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({
      'success': true,
      'primaryLanguage': primaryLang,
      'steamLanguage': primaryLang == 'en-US' ? 'english' : 'brazilian',
      'tags': items.map((t) => t.displayName).toList(),
      'tagItems': items
          .map((t) => {
                'tagId': t.tagId,
                'canonicalEn': t.canonicalEn,
                'displayName': t.displayName,
              })
          .toList(),
    }));
    await res.close();
  }

  static Future<void> _handleLaunchersAutocomplete(HttpRequest request, HttpResponse res) async {
    final kind = (request.uri.queryParameters['kind'] ?? 'tag').trim().toLowerCase();
    final q = request.uri.queryParameters['q'] ?? '';
    final reqLang = request.uri.queryParameters['lang'];
    String primaryLang = reqLang?.trim().isNotEmpty == true ? reqLang!.trim() : 'pt-BR';
    if (reqLang == null || reqLang.trim().isEmpty) {
      try {
        primaryLang = await getPrimaryLanguage();
      } catch (_) {}
    }
    res.headers.contentType = ContentType.json;
    if (kind == 'game' || kind == 'games') {
      final results = await searchSteamGamesAutocomplete(query: q, lang: primaryLang);
      res.write(jsonEncode({
        'success': true,
        'kind': 'game',
        'primaryLanguage': primaryLang,
        'results': results
            .map((g) => {
                  'appId': g.appId,
                  'title': g.title,
                  'tinyImage': g.tinyImage,
                  'source': g.source,
                })
            .toList(),
      }));
    } else {
      final results = await searchSteamTagsAutocomplete(query: q, lang: primaryLang);
      res.write(jsonEncode({
        'success': true,
        'kind': 'tag',
        'primaryLanguage': primaryLang,
        'results': results
            .map((t) => {
                  'tagId': t.tagId,
                  'canonicalEn': t.canonicalEn,
                  'displayName': t.displayName,
                })
            .toList(),
      }));
    }
    await res.close();
  }

  /// `launcher` devolvido por `lookup_steam_game_metadata` quando o provedor falhou e não há tags
  /// conhecidas (`LOOKUP_FAILED_SOURCE` em `rust/src/steam_api.rs`).
  static const String _launcherLookupFailedMarker = 'lookup_failed';
  static const int _launcherTitleLookupLimit = 24;
  static const int _launcherLookupWorkers = 6;
  static const Duration _launcherLookupDeadline = Duration(seconds: 10);

  static const Set<String> _launcherStoreHosts = {
    'store.steampowered.com',
    'steamcommunity.com',
    'store.epicgames.com',
    'epicgames.com',
    'gog.com',
    'itch.io',
    'lutris.net',
  };

  /// URL relativa ou ausente vem de um cartão da própria loja; só um host alheio é "fora de loja".
  static bool _isLauncherStoreUrl(String url) {
    final host = (Uri.tryParse(url.trim())?.host ?? '').toLowerCase();
    return host.isEmpty || _launcherStoreHosts.any((d) => host == d || host.endsWith('.$d'));
  }

  static const Set<String> _genericStorefrontTitles = {
    '', 'steam', 'steam search', 'busca steam', 'resultados da busca', 'search',
    'welcome to steam', 'bem-vindo ao steam', 'bem vindo ao steam', 'sign in',
    'iniciar sessao', 'login', 'age verification', 'verificacao de idade', 'epic games',
    'epic games store', 'gog', 'gog.com', 'gog com', 'itch', 'itch.io', 'itch io', 'lutris',
    'lutris.net', 'games', 'games - lutris', 'top games', 'browse games', 'browse', 'store',
    'home', 'explore',
  };

  /// Igual a `is_generic_storefront_title` do Rust.
  static bool _isGenericStorefrontTitle(String title) {
    final norm = _normalizeLauncherText(title);
    return _genericStorefrontTitles.contains(norm) ||
        norm.startsWith('top free ') ||
        norm.startsWith('top paid ') ||
        norm.startsWith('top games ') ||
        norm.endsWith(' on itch.io') ||
        norm.endsWith(' on itch io') ||
        norm.endsWith(' - lutris');
  }

  /// Consulta as tags com poucos pedidos ao mesmo tempo e prazo total. O que falhar, passar do
  /// limite ou não terminar a tempo fica marcado como `lookupFailed` (nunca como "sem tags").
  static Future<void> _lookupLauncherItems(
    List<_LauncherResolveItem> items,
    FocusFiltersDto filters,
    Map<String, String> canonical,
  ) async {
    final groups = <String, List<_LauncherResolveItem>>{};
    var titleLookups = 0;
    for (final item in items) {
      final appId = item.appId;
      if (appId == null) {
        if (item.isSearchQuery || item.title.isEmpty) continue;
        if (_decideLauncherBlock(item, filters, canonical).matchType != null) continue;
      }
      final key = appId != null ? 'app:$appId' : 't:${_normalizeLauncherText(item.title)}';
      final known = groups[key];
      if (known != null) {
        known.add(item);
      } else if (appId == null && titleLookups >= _launcherTitleLookupLimit) {
        item.lookupFailed = true;
      } else {
        if (appId == null) titleLookups++;
        groups[key] = [item];
      }
    }

    final pending = groups.values.toList();
    final elapsed = Stopwatch()..start();
    var next = 0;
    Future<void> worker() async {
      while (next < pending.length) {
        final group = pending[next++];
        final left = _launcherLookupDeadline - elapsed.elapsed;
        LauncherGameDto? meta;
        var failed = left <= Duration.zero;
        if (!failed) {
          try {
            meta = await lookupSteamGameMetadata(query: group.first.title, appId: group.first.appId)
                .timeout(left);
            failed = meta?.launcher == _launcherLookupFailedMarker;
          } catch (_) {
            failed = true;
          }
        }
        for (final item in group) {
          item.meta = meta;
          item.lookupFailed = failed;
        }
      }
    }

    await Future.wait([for (var i = 0; i < _launcherLookupWorkers; i++) worker()]);
  }

  /// Mesma decisão de `decide_app_block` (`rust/src/steam_api.rs`), usada no Linux.
  static ({String? matchType, String? matchedTerm, String reason, bool transientError})
      _decideLauncherBlock(
    _LauncherResolveItem item,
    FocusFiltersDto filters,
    Map<String, String> canonical,
  ) {
    if (!filters.launcherFilterEnabled ||
        (filters.launcherBlockedTags.isEmpty && filters.launcherBlockedNames.isEmpty)) {
      return (matchType: null, matchedTerm: null, reason: '', transientError: false);
    }
    String compact(String s) => s.replaceAll(RegExp(r'[^a-z0-9]'), '');
    final meta = item.meta;

    // O nome vale no título da página e no título do provedor.
    final titles = [
      _normalizeLauncherText(item.title),
      if (meta != null) _normalizeLauncherText(meta.title),
    ];
    for (final bn in filters.launcherBlockedNames) {
      final nn = _normalizeLauncherText(bn);
      final nc = compact(nn);
      if (nn.isNotEmpty &&
          titles.any((t) => t.contains(nn) || (nc.length >= 3 && compact(t).contains(nc)))) {
        return (
          matchType: 'NOME',
          matchedTerm: bn,
          reason: 'Bloqueado pelo filtro de nome "$bn"',
          transientError: false,
        );
      }
    }

    final terms = <String>{
      for (final t in item.siteTags) ...[t, canonical[t] ?? t],
      if (meta != null) ...meta.tags,
      if (meta != null) ...meta.genres,
      if (meta != null) ...meta.categories,
    }.map(_normalizeLauncherText).where((t) => t.isNotEmpty).toList();
    bool hits(String blocked) {
      final nt = _normalizeLauncherText(blocked);
      if (nt.isEmpty) return false;
      final ct = compact(nt);
      final umbrella = _isUmbrellaAdultTag(nt);
      return terms.any((c) =>
          c == nt ||
          (umbrella && _isExplicitAdultTagCandidate(c)) ||
          (ct.isNotEmpty && compact(c) == ct) ||
          (nt.length >= 4 && c.contains(nt)));
    }

    for (final bt in filters.launcherBlockedTags) {
      if (hits(bt) || hits(canonical[bt] ?? bt)) {
        final label = meta?.launcher.trim() ?? '';
        final source = (label.isEmpty || label == _launcherLookupFailedMarker) ? 'Página' : label;
        return (
          matchType: 'TAG',
          matchedTerm: bt,
          reason: 'Bloqueado pela tag "$bt" ($source)',
          transientError: false,
        );
      }
    }

    if (item.lookupFailed &&
        item.siteTags.isEmpty &&
        filters.launcherBlockedTags.isNotEmpty &&
        _isLauncherStoreUrl(item.url)) {
      return (
        matchType: 'FAIL_CLOSED',
        matchedTerm: null,
        reason: 'Tags não verificadas (falha ao consultar Steam/provedor; bloqueado por segurança)',
        transientError: true,
      );
    }
    return (matchType: null, matchedTerm: null, reason: '', transientError: item.lookupFailed);
  }

  static Future<void> _handleLaunchersResolve(HttpRequest request, HttpResponse res) async {
    if (request.method != 'POST') {
      res.statusCode = HttpStatus.methodNotAllowed;
      await res.close();
      return;
    }
    try {
      final bodyStr = await utf8.decoder.bind(request).join();
      final decoded = jsonDecode(bodyStr);
      final rawItems = (decoded is Map && decoded['items'] is List)
          ? (decoded['items'] as List)
          : const [];
      FocusFiltersDto filters;
      try {
        filters = await getFocusFilters();
      } catch (_) {
        filters = _defaultFocusFilters;
      }
      final hasRules = filters.launcherFilterEnabled &&
          (filters.launcherBlockedTags.isNotEmpty || filters.launcherBlockedNames.isNotEmpty);
      final forceLookup = decoded is Map && decoded['forceLookup'] == true;

      final items = <_LauncherResolveItem>[];
      for (var i = 0; i < rawItems.length && i < 120; i++) {
        final item = rawItems[i];
        if (item is! Map) continue;
        final url = (item['url'] ?? '').toString();
        var title = (item['title'] ?? '').toString().trim();
        if (_isGenericStorefrontTitle(title)) title = '';
        final rawAppId = item['appId'];
        final siteTags = _parseStringListField(item['siteTags']);
        final isSearchQuery = item['isSearchQuery'] == true;
        // Termo buscado na loja vale como nome OU tag, como no Rust.
        if (isSearchQuery && title.isNotEmpty) siteTags.add(title);
        items.add(_LauncherResolveItem(
          id: (item['id'] ?? i).toString(),
          url: url,
          title: title,
          appId: (rawAppId is num && rawAppId > 0) ? rawAppId.toInt() : _extractSteamAppIdFromUrl(url),
          siteTags: siteTags,
          isSearchQuery: isSearchQuery,
        ));
      }

      // Tags da página e regras na mesma língua (inglês canônico), como no Rust.
      final canonical = <String, String>{};
      if (filters.launcherFilterEnabled && filters.launcherBlockedTags.isNotEmpty) {
        final raw = <String>{
          ...filters.launcherBlockedTags,
          for (final item in items) ...item.siteTags,
        }.toList();
        try {
          final entries = await getTagDisplayMap(tags: raw);
          if (entries.length == raw.length) {
            for (var i = 0; i < raw.length; i++) {
              canonical[raw[i]] = entries[i].canonicalEn;
            }
          }
        } catch (_) {}
      }

      if (hasRules || forceLookup) {
        await _lookupLauncherItems(items, filters, canonical);
      }

      final results = <Map<String, dynamic>>[];
      for (final item in items) {
        final meta = item.meta;
        final decision = _decideLauncherBlock(item, filters, canonical);
        results.add({
          'id': item.id,
          'appId': meta?.appId ?? item.appId,
          'title': (meta != null && meta.title.trim().isNotEmpty) ? meta.title : item.title,
          'tags': <String>{
            ...item.siteTags,
            if (meta != null) ...meta.tags,
            if (meta != null) ...meta.genres,
            if (meta != null) ...meta.categories,
          }.toList(),
          'blocked': decision.matchType != null,
          'matchType': decision.matchType,
          'matchedTerm': decision.matchedTerm,
          'reason': decision.reason,
          'transientError': decision.transientError,
        });
      }

      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({
        'success': true,
        'filterEnabled': filters.launcherFilterEnabled,
        'results': results,
      }));
      await res.close();
    } catch (err) {
      res.statusCode = HttpStatus.badRequest;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'error': err.toString()}));
      await res.close();
    }
  }

  static Future<({bool active, int? endsAtUtc})> _pomodoroFocusState() async {
    try {
      final s = await getPomodoroState();
      if (s.phase == 'FOCUS') {
        final rem = s.remainingSeconds.toInt();
        final nowSec = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
        return (active: true, endsAtUtc: rem > 0 ? nowSec + rem : null);
      }
    } catch (_) {}
    return (active: false, endsAtUtc: null);
  }

  static Future<Set<String>> _completelyBlockedRuleIds() async {
    try {
      final allRules = await getAllRules();
      return {
        for (final r in allRules)
          if (r.isBlockedCompletely) r.entityId.toLowerCase(),
      };
    } catch (_) {
      return const <String>{};
    }
  }

  @visibleForTesting
  static String formatLocalHhmmForTest(int epochUtc) => _formatLocalHhmm(epochUtc);

  static String _formatLocalHhmm(int epochUtc) =>
      formatLockedTs(epochUtc, '%H:%M');

  static bool _isFilterGuardBlocked(String serviceParam, String target) {
    if (!Platform.isAndroid) return false;
    final serviceId = _resolveFilterGuardServiceId(serviceParam, target);
    try {
      final active = getActiveFilterGuardServices();
      return serviceId != null && active.contains(serviceId);
    } catch (_) {
      return true;
    }
  }

  static Future<bool> _isWhitelistedTarget(String rawTarget, String title) async {
    try {
      final whitelistGroups = await getAllWhitelistGroups();
      for (final wg in whitelistGroups) {
        if (matchWhitelistItemsTarget(
          items: wg.items,
          target: rawTarget,
          title: title,
        )) {
          return true;
        }
      }
    } catch (_) {}
    return false;
  }

  /// Entre as regras que casam com o site: a bloqueada vence; sem bloqueada, a que pede respiro;
  /// senão, a de menor tempo restante. Regra parada hoje é ignorada, como no Rust.
  /// Empate: a primeira da lista.
  static SiteStatusDto? _findMatchedSiteRule(
    List<SiteStatusDto> sites,
    String rawTarget,
    String title,
  ) {
    int rank(SiteStatusDto s) {
      if (s.isBlocked) return 0;
      return s.breathSeconds > 0 && _getBreathGrace(s.entityId) == null ? 1 : 2;
    }

    SiteStatusDto? best;
    for (final s in sites) {
      if (_isIdleRule(s) || !matchSiteRuleTarget(
        entityId: s.entityId,
        targetType: s.targetType,
        pattern: s.pattern,
        target: rawTarget,
        title: title,
      )) {
        continue;
      }
      final order = best == null ? -1 : rank(s).compareTo(rank(best));
      if (order < 0 || (order == 0 && s.remainingSeconds < best!.remainingSeconds)) {
        best = s;
      }
    }
    return best;
  }

  static bool _isSelfProtectedTarget(String rawTarget) {
    final clean = rawTarget.trim();
    if (clean.isEmpty) return false;
    if (SelfGuard.isChronosTargetSafe(clean)) return true;
    final parsed = Uri.tryParse(clean);
    if (parsed != null &&
        SelfGuard.isLoopbackHost(parsed.host.toLowerCase()) &&
        _server != null &&
        parsed.hasPort &&
        parsed.port == _server!.port) {
      return true;
    }
    return false;
  }

  /// Endpoint somente-leitura para a página `/blocked` no Android verificar se a regra foi liberada.
  static Future<void> _handleBlockedState(HttpRequest request, HttpResponse res) async {
    final urlParam = (request.uri.queryParameters['url'] ?? '').trim();
    final parsedUri = Uri.tryParse(urlParam);
    final scheme = parsedUri?.scheme.toLowerCase() ?? '';
    if (urlParam.isEmpty ||
        parsedUri == null ||
        (scheme != 'http' && scheme != 'https') ||
        parsedUri.host.trim().isEmpty) {
      res.statusCode = HttpStatus.badRequest;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'error': 'invalid url'}));
      await res.close();
      return;
    }
    if (_isSelfProtectedTarget(urlParam)) {
      res.statusCode = HttpStatus.ok;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'blocked': false}));
      await res.close();
      return;
    }

    final entityParam = (request.uri.queryParameters['entity'] ?? '').trim().toLowerCase();
    final serviceParam = (request.uri.queryParameters['service'] ?? '').trim().toLowerCase();
    final target = urlParam.toLowerCase();

    var blocked = false;
    if (entityParam == 'filter_guard') {
      blocked = _isFilterGuardBlocked(serviceParam, target);
    } else {
      var adultBlocked = false;
      try {
        final af = getAdultFilter();
        if (af.enabled) {
          final isAllowed = AdultDomainList.isAllowlisted(urlParam, af.allowlist);
          if (!isAllowed && af.useDomainList && AdultDomainList.isAdultDomain(urlParam)) {
            adultBlocked = true;
          }
        }
      } catch (_) {}

      if (adultBlocked) {
        blocked = true;
      } else if (await _isWhitelistedTarget(urlParam, '')) {
        blocked = false;
      } else {
        final sites = await getAllSiteRulesStatus();
        final matched = _findMatchedSiteRule(sites, urlParam, '');
        blocked = matched?.isBlocked ?? false;
      }
    }

    res.statusCode = HttpStatus.ok;
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({'blocked': blocked}));
    await res.close();
  }

  static Future<void> _handleApiCheck(HttpRequest request, HttpResponse res) async {
    final urlParam = request.uri.queryParameters['url'] ?? '';
    final domainParam = request.uri.queryParameters['domain'] ?? '';
    final titleParam = request.uri.queryParameters['title'] ?? '';
    final rawTarget = urlParam.isNotEmpty ? urlParam : domainParam;
    final target = rawTarget.toLowerCase();

    if (_isSelfProtectedTarget(rawTarget)) {
      res.statusCode = HttpStatus.ok;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'blocked': false, 'matched': false}));
      await res.close();
      return;
    }

    // A página /blocked consulta o site bloqueado para voltar sozinha quando liberar: isso não é
    // a aba ativa (senão o motor acha que o site ainda está aberto e age de novo).
    if (urlParam.isNotEmpty && request.uri.queryParameters['from'] != 'blockpage') {
      _recordActiveBrowserTab(urlParam, titleParam);
    }

    final entityParam = (request.uri.queryParameters['entity'] ?? '').trim().toLowerCase();
    final serviceParam = (request.uri.queryParameters['service'] ?? '').trim().toLowerCase();
    if (entityParam == 'filter_guard') {
      // FG-9: guarda desligada no desktop; apenas Android mantém /api/check ativo para filter_guard.
      final stillGuarded = _isFilterGuardBlocked(serviceParam, target);
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({
        'blocked': stillGuarded,
        'entityId': 'filter_guard',
        'reason': stillGuarded ? 'filter_unsupported' : '',
      }));
      await res.close();
      return;
    }

    // 0. Checa Filtro Adulto (+18 e SafeSearch)
    try {
      final af = getAdultFilter();
      if (af.enabled) {
        final isAllowed = AdultDomainList.isAllowlisted(rawTarget, af.allowlist);
        if (!isAllowed && af.useDomainList && AdultDomainList.isAdultDomain(rawTarget)) {
          res.headers.contentType = ContentType.json;
          res.write(jsonEncode({
            'blocked': true,
            'entityId': 'adult_filter',
            'displayName': 'Conteúdo adulto',
            'reason': 'Conteúdo adulto bloqueado',
            'remainingSeconds': 0,
            'dailyQuotaSeconds': 0,
            'targetType': 'ADULT',
          }));
          await res.close();
          return;
        }

        if (af.safeSearch) {
          final safeRedirect = AdultDomainList.computeSafeSearchRedirect(rawTarget);
          if (safeRedirect != null && safeRedirect != rawTarget) {
            res.headers.contentType = ContentType.json;
            res.write(jsonEncode({
              'blocked': false,
              'safeSearchRedirect': safeRedirect,
            }));
            await res.close();
            return;
          }
        }
      }
    } catch (_) {}

    // 1. Checa Whitelist primeiro (pelo núcleo Rust via FRB)
    if (await _isWhitelistedTarget(rawTarget, titleParam)) {
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'blocked': false, 'whitelisted': true}));
      await res.close();
      return;
    }

    final sites = await getAllSiteRulesStatus();
    final matched = _findMatchedSiteRule(sites, rawTarget, titleParam);

    res.headers.contentType = ContentType.json;
    if (matched != null) {
      final graceUntil = _getBreathGrace(matched.entityId);
      final requiresBreath = !matched.isBlocked && matched.breathSeconds > 0 && graceUntil == null;
      String? blockReason;
      int? focusEndsAt;
      if (matched.isBlocked) {
        final pomo = await _pomodoroFocusState();
        if (pomo.active) {
          final completelyIds = await _completelyBlockedRuleIds();
          var nonFocus = completelyIds.contains(matched.entityId.toLowerCase());
          if (!nonFocus && rawTarget.isNotEmpty) {
            try {
              final d = await evaluateForeground(identity: rawTarget);
              if (d.isBlocked &&
                  d.reason.isNotEmpty &&
                  d.reason != 'pomodoro' &&
                  d.reason != 'quota') {
                nonFocus = true;
              }
            } catch (_) {}
          }
          if (!nonFocus) {
            blockReason = 'focus';
            focusEndsAt = pomo.endsAtUtc;
          }
        }
      }
      res.write(jsonEncode({
        'blocked': matched.isBlocked,
        'entityId': matched.entityId,
        'displayName': matched.displayName,
        'remainingSeconds': matched.remainingSeconds,
        'dailyQuotaSeconds': matched.dailyQuotaSeconds,
        'emergencyTokensRemaining': matched.emergencyTokensRemaining,
        'targetType': matched.targetType,
        'counting': !matched.isBlocked && matched.consumedSeconds > 0,
        'breathSeconds': matched.breathSeconds,
        'breathGraceUntil': graceUntil,
        'requiresBreath': requiresBreath,
        'blockReason': ?blockReason,
        'focusEndsAt': ?focusEndsAt,
      }));
    } else {
      res.write(jsonEncode({
        'blocked': false,
        'matched': false,
      }));
    }
    await res.close();
  }

  static Future<void> _handleEmergencyToken(HttpRequest request, HttpResponse res) async {
    String entityId = request.uri.queryParameters['entityId'] ?? '';

    if (entityId.isEmpty) {
      final bodyStr = await utf8.decodeStream(request);
      if (bodyStr.isNotEmpty) {
        try {
          final json = jsonDecode(bodyStr);
          if (json is Map && json['entityId'] != null) {
            entityId = json['entityId'].toString();
          }
        } catch (_) {}
      }
    }

    if (entityId.isEmpty) {
      res.statusCode = HttpStatus.badRequest;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'message': 'entityId é obrigatório.'}));
      await res.close();
      return;
    }

    final feedback = await consumeEmergencyToken(entityId: entityId);
    if (feedback.success) {
      nudgeObservers();
    }
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({
      'success': feedback.success,
      'message': feedback.message,
    }));
    await res.close();
  }

  static Future<void> _handleYoutubeTypes(HttpResponse res) async {
    List<YtContentTypeDto> typesDto = const [];
    try {
      typesDto = getYoutubeContentTypes();
    } catch (_) {}
    final types = typesDto.map((t) => {'id': t.id, 'label': t.label}).toList();

    final wl = <String>{};
    try {
      final whitelistGroups = await getAllWhitelistGroups();
      for (final g in whitelistGroups) {
        final raw = g.items.trim();
        if (!raw.startsWith('{')) continue;
        try {
          final decoded = jsonDecode(raw);
          if (decoded is Map && decoded['yt_types'] is List) {
            for (final item in decoded['yt_types']) {
              if (item is String && item.isNotEmpty) {
                wl.add(item);
              } else if (item is Map && item['type'] is String) {
                wl.add(item['type'] as String);
              }
            }
          }
        } catch (_) {}
      }
    } catch (_) {}

    final sortedWl = wl.toList()..sort();
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({
      'success': true,
      'types': types,
      'whitelistTypes': sortedWl,
    }));
    await res.close();
  }

  static final RegExp _ytVideoIdPattern = RegExp(r'^[A-Za-z0-9_-]{11}$');

  static Future<void> _handleYoutubeClassify(HttpRequest request, HttpResponse res) async {
    List<dynamic> items = const [];
    try {
      final bodyStr = await utf8.decoder.bind(request).join();
      if (bodyStr.isNotEmpty) {
        final decoded = jsonDecode(bodyStr);
        if (decoded is Map && decoded['items'] is List) {
          items = decoded['items'] as List;
        }
      }
    } catch (_) {}

    final results = <Map<String, dynamic>>[];
    for (final it in items.take(80)) {
      if (it is! Map) continue;
      final id = it['id'];
      final videoId = it['videoId'];
      if (id is! String ||
          videoId is! String ||
          !_ytVideoIdPattern.hasMatch(videoId)) {
        continue;
      }
      List<String>? types;
      try {
        types = classifyYoutubeCachedOrSpawn(videoId: videoId);
      } catch (_) {}
      if (types != null) {
        results.add({
          'id': id,
          'types': types,
          'known': true,
        });
      } else {
        results.add({
          'id': id,
          'types': <String>[],
          'known': false,
        });
      }
    }

    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({
      'success': true,
      'results': results,
    }));
    await res.close();
  }

  static Future<void> _handleBreathStart(HttpRequest request, HttpResponse res) async {
    var entityId = request.uri.queryParameters['entityId'] ?? '';

    if (request.method == 'POST' && entityId.isEmpty) {
      try {
        final bodyStr = await utf8.decoder.bind(request).join();
        if (bodyStr.isNotEmpty) {
          final decoded = jsonDecode(bodyStr);
          if (decoded is Map && decoded['entityId'] != null) {
            entityId = decoded['entityId'].toString();
          }
        }
      } catch (_) {}
    }

    bool success = false;
    String message = '';
    try {
      final feedback = await startBreathPrompt(entityId: entityId);
      success = feedback.success;
      message = feedback.message;
    } catch (e) {
      success = false;
      message = e.toString();
    }

    res.headers.contentType = ContentType.json;
    if (success) {
      res.write(jsonEncode({'success': true}));
    } else {
      res.write(jsonEncode({'success': false, 'message': message}));
    }
    await res.close();
  }

  static Future<void> _handleBreathComplete(HttpRequest request, HttpResponse res) async {
    var entityId = request.uri.queryParameters['entityId'] ?? '';
    var entity = request.uri.queryParameters['entity'] ?? '';

    if (request.method == 'POST' && (entityId.isEmpty || entity.isEmpty)) {
      try {
        final bodyStr = await utf8.decoder.bind(request).join();
        if (bodyStr.isNotEmpty) {
          final decoded = jsonDecode(bodyStr);
          if (decoded is Map) {
            if (entityId.isEmpty && decoded['entityId'] != null) {
              entityId = decoded['entityId'].toString();
            }
            if (entity.isEmpty && decoded['entity'] != null) {
              entity = decoded['entity'].toString();
            }
          }
        }
      } catch (_) {}
    }

    bool success = false;
    String message = '';
    try {
      final feedback = await completeBreathPrompt(
        entityId: entityId,
        entity: entity.isNotEmpty ? entity : null,
      );
      success = feedback.success;
      message = feedback.message;
    } catch (e) {
      success = false;
      message = e.toString();
    }

    final nowSecs = _now().toUtc().millisecondsSinceEpoch ~/ 1000;
    final graceUntil = nowSecs + _breathGraceSeconds;
    if (success) {
      final grace = (grantedAt: nowSecs, until: graceUntil, uptime: _uptimeNow());
      if (entityId.isNotEmpty) _breathGraces[entityId.toLowerCase()] = grace;
      if (entity.isNotEmpty) _breathGraces[entity.toLowerCase()] = grace;
    }

    res.headers.contentType = ContentType.json;
    if (success) {
      res.write(jsonEncode({'success': true, 'graceUntil': graceUntil}));
    } else {
      res.write(jsonEncode({'success': false, 'message': message}));
    }
    await res.close();
  }

  static Future<void> _handleBreathGiveUp(HttpRequest request, HttpResponse res) async {
    var entityId = request.uri.queryParameters['entityId'] ?? '';
    var entity = request.uri.queryParameters['entity'] ?? '';

    if (request.method == 'POST' && (entityId.isEmpty || entity.isEmpty)) {
      try {
        final bodyStr = await utf8.decoder.bind(request).join();
        if (bodyStr.isNotEmpty) {
          final decoded = jsonDecode(bodyStr);
          if (decoded is Map) {
            if (entityId.isEmpty && decoded['entityId'] != null) {
              entityId = decoded['entityId'].toString();
            }
            if (entity.isEmpty && decoded['entity'] != null) {
              entity = decoded['entity'].toString();
            }
          }
        }
      } catch (_) {}
    }

    if (entityId.isNotEmpty) _breathGraces.remove(entityId.toLowerCase());
    if (entity.isNotEmpty) _breathGraces.remove(entity.toLowerCase());

    bool success = true;
    String message = '';
    try {
      final feedback = await giveUpBreathPrompt(
        entityId: entityId,
        entity: entity.isNotEmpty ? entity : null,
        address: '',
      );
      success = feedback.success;
      message = feedback.message;
    } catch (_) {}

    res.headers.contentType = ContentType.json;
    if (success) {
      res.write(jsonEncode({'success': true}));
    } else {
      res.write(jsonEncode({'success': false, 'message': message}));
    }
    await res.close();
  }

  static Future<void> _handleAttempt(HttpRequest request, HttpResponse res) async {
    var entityId = request.uri.queryParameters['entityId'] ?? '';
    var entity = request.uri.queryParameters['entity'] ?? '';
    var kind = request.uri.queryParameters['kind'] ?? 'blocked';

    if (request.method == 'POST' && (entityId.isEmpty || entity.isEmpty)) {
      try {
        final bodyStr = await utf8.decoder.bind(request).join();
        if (bodyStr.isNotEmpty) {
          final decoded = jsonDecode(bodyStr);
          if (decoded is Map) {
            if (entityId.isEmpty && decoded['entityId'] != null) {
              entityId = decoded['entityId'].toString();
            }
            if (entity.isEmpty && decoded['entity'] != null) {
              entity = decoded['entity'].toString();
            }
            if (decoded['kind'] != null) {
              kind = decoded['kind'].toString();
            }
          }
        }
      } catch (_) {}
    }

    bool recorded = false;
    try {
      recorded = await recordOpenAttempt(
        entity: entity.isNotEmpty ? entity : entityId,
        ruleId: entityId,
        kind: kind,
      );
    } catch (_) {}

    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({'success': true, 'recorded': recorded}));
    await res.close();
  }

  static Future<void> _handleExtDiag(HttpRequest request, HttpResponse res) async {
    final msg = request.uri.queryParameters['msg'] ?? '';
    final rep = request.uri.queryParameters['reporter'] ?? '';
    if (kDebugMode && msg.isNotEmpty) {
      debugPrint('chronos ext diag [$rep]: $msg');
    }
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({'ok': true}));
    await res.close();
  }

  static File _navTimelineLogFile() {
    final overrideDir = navTimelineDataDirForTest;
    final dir = (overrideDir != null && overrideDir.isNotEmpty)
        ? overrideDir
        : ChronosProfile.dataDir;
    return File('$dir${Platform.pathSeparator}nav_timeline.log');
  }

  static String _sanitizeTimelineField(Object? raw) {
    if (raw == null) return '';
    return raw.toString().replaceAll('\r', ' ').replaceAll('\n', ' ');
  }

  static String _formatNavTimelineLine(dynamic entry) {
    final nowIso = DateTime.now().toUtc().toIso8601String();
    if (entry is! Map) {
      return '$nowIso ${_sanitizeTimelineField(entry)}';
    }
    final ts = entry['ts'];
    final tsLabel = ts is num
        ? DateTime.fromMillisecondsSinceEpoch(ts.toInt(), isUtc: true).toIso8601String()
        : nowIso;
    final navId = _sanitizeTimelineField(entry['navId']);
    final dtMs = entry['dtMs'];
    final tabId = entry['tabId'];
    final event = _sanitizeTimelineField(entry['event']);
    final parts = <String>[
      tsLabel,
      if (navId.isNotEmpty) 'nav=$navId',
      if (dtMs != null) 'dt=+${_sanitizeTimelineField(dtMs)}ms',
      if (tabId != null) 'tab=${_sanitizeTimelineField(tabId)}',
      if (event.isNotEmpty) 'event=$event',
    ];
    const reserved = {'ts', 'navId', 'dtMs', 'tabId', 'event'};
    for (final kv in entry.entries) {
      final k = _sanitizeTimelineField(kv.key);
      if (reserved.contains(k) || kv.value == null) continue;
      final v = kv.value is Map || kv.value is List
          ? _sanitizeTimelineField(jsonEncode(kv.value))
          : _sanitizeTimelineField(kv.value);
      parts.add('$k=$v');
    }
    return parts.join(' ');
  }

  static void _appendNavTimelineLines(List<String> lines) {
    if (lines.isEmpty) return;
    final payload = '${lines.join('\n')}\n';
    final bytes = utf8.encode(payload);
    final file = _navTimelineLogFile();
    if (!file.parent.existsSync()) {
      file.parent.createSync(recursive: true);
    }
    if (file.existsSync()) {
      final currentLen = file.lengthSync();
      if (currentLen >= _navTimelineMaxBytes ||
          currentLen + bytes.length > _navTimelineMaxBytes) {
        final rotated = File('${file.path}.1');
        if (rotated.existsSync()) {
          rotated.deleteSync();
        }
        file.renameSync(rotated.path);
      }
    }
    file.writeAsBytesSync(bytes, mode: FileMode.append, flush: true);
  }

  static Future<void> _handleDebugNavTimeline(
    HttpRequest request,
    HttpResponse res,
  ) async {
    if (request.method != 'POST') {
      res.statusCode = HttpStatus.methodNotAllowed;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'error': 'Method Not Allowed'}));
      await res.close();
      return;
    }

    final bodyBytes = <int>[];
    const maxBodyBytes = 1024 * 1024;
    await for (final chunk in request) {
      if (bodyBytes.length + chunk.length > maxBodyBytes) {
        res.statusCode = HttpStatus.requestEntityTooLarge;
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode({'success': false, 'error': 'Payload too large'}));
        await res.close();
        return;
      }
      bodyBytes.addAll(chunk);
    }

    dynamic decoded;
    try {
      decoded = jsonDecode(utf8.decode(bodyBytes));
    } catch (_) {
      res.statusCode = HttpStatus.badRequest;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'error': 'Invalid JSON'}));
      await res.close();
      return;
    }

    final List<dynamic> events;
    if (decoded is Map && decoded['events'] is List) {
      events = decoded['events'] as List<dynamic>;
    } else if (decoded is List) {
      events = decoded;
    } else if (decoded is Map) {
      events = [decoded];
    } else {
      res.statusCode = HttpStatus.badRequest;
      res.headers.contentType = ContentType.json;
      res.write(jsonEncode({'success': false, 'error': 'Invalid events payload'}));
      await res.close();
      return;
    }

    final lines = events.map(_formatNavTimelineLine).toList(growable: false);
    _appendNavTimelineLines(lines);

    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({'ok': true, 'written': lines.length}));
    await res.close();
  }

  static Future<void> _handleAdultLog(HttpRequest request, HttpResponse res) async {
    var url = request.uri.queryParameters['url'] ?? '';
    var kind = request.uri.queryParameters['kind'] ?? '';
    if (url.isEmpty && request.method == 'POST') {
      try {
        final bodyStr = await utf8.decodeStream(request);
        if (bodyStr.isNotEmpty) {
          final json = jsonDecode(bodyStr);
          if (json is Map) {
            url = json['url']?.toString() ?? '';
            kind = json['kind']?.toString() ?? '';
          }
        }
      } catch (_) {}
    }
    if (url.isNotEmpty) {
      try {
        await logAdultAttempt(
          url: url,
          kind: kind.isNotEmpty ? kind : 'adult_social',
        );
      } catch (_) {}
    }
    res.headers.contentType = ContentType.json;
    res.write(jsonEncode({'ok': true}));
    await res.close();
  }

  static String? _resolveFilterGuardServiceId(String serviceParam, String target) {
    String? mapId(String raw) {
      switch (raw.trim().toLowerCase()) {
        case 'youtube':
        case 'yt':
          return 'youtube';
        case 'instagram':
        case 'ig':
          return 'instagram';
        case 'tiktok':
        case 'tt':
          return 'tiktok';
        case 'linkedin':
        case 'li':
          return 'linkedin';
        case 'x':
        case 'twitter':
        case 'tw':
          return 'x';
        case 'reddit':
        case 'rd':
          return 'reddit';
        default:
          return null;
      }
    }

    final fromParam = mapId(serviceParam);
    if (fromParam != null) return fromParam;

    final host = _extractHostFromUrl(target).toLowerCase();
    final candidate = host.isNotEmpty ? host : target.trim().toLowerCase();
    if (candidate == 'music.youtube.com' ||
        candidate == 'kids.youtube.com' ||
        candidate == 'youtubekids.com' ||
        candidate.endsWith('.youtubekids.com')) {
      return null;
    }
    bool matchesDomain(String domain) =>
        candidate == domain || candidate.endsWith('.$domain');

    if (matchesDomain('youtube.com') ||
        matchesDomain('youtu.be') ||
        matchesDomain('youtube-nocookie.com')) {
      return 'youtube';
    }
    if (matchesDomain('instagram.com') || matchesDomain('instagr.am')) {
      return 'instagram';
    }
    if (matchesDomain('tiktok.com')) return 'tiktok';
    if (matchesDomain('linkedin.com') || matchesDomain('lnkd.in')) return 'linkedin';
    if (matchesDomain('x.com') || matchesDomain('twitter.com')) return 'x';
    if (matchesDomain('reddit.com') || matchesDomain('redd.it')) return 'reddit';
    return mapId(target);
  }

  static Future<void> _handleExtensionReinstall(HttpRequest request, HttpResponse res) async {
    if (request.method != 'GET') {
      res.statusCode = HttpStatus.methodNotAllowed;
      res.headers.contentType = ContentType.text;
      res.write('405 - Método não permitido');
      await res.close();
      return;
    }

    final family = normalizeSupportedBrowserFamily(request.uri.queryParameters['browser'] ?? '');
    if (family == null) {
      res.statusCode = HttpStatus.badRequest;
      res.headers.contentType = ContentType.text;
      res.write('400 - Navegador inválido');
      await res.close();
      return;
    }

    final now = (reinstallNowForTest ?? DateTime.now)();
    final lastAt = _lastExtensionReinstallAt[family];
    if (lastAt == null || now.difference(lastAt) >= _reinstallCooldown || lastAt.isAfter(now)) {
      _lastExtensionReinstallAt[family] = now;
      final opener = openReinstallForBrowserForTest ?? BrowserExtensionInstaller.openReinstallForBrowser;
      unawaited(Future<void>.sync(() => opener(family)).catchError((_) {}));
    }

    final browserName = _escapeHtml(browserFamilyDisplayName(family));
    res.statusCode = HttpStatus.ok;
    res.headers.contentType = ContentType.html;
    res.write('''<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Reinstalar extensão - Chronos</title>
  <style>
    * { box-sizing: border-box; margin: 0; padding: 0; }
    body { background: radial-gradient(circle at 50% 20%, #1a1e24 0%, #0d1117 80%, #080a0d 100%); color: #e6edf3; font-family: system-ui, -apple-system, sans-serif; min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; }
    .container { max-width: 520px; width: 100%; background: rgba(22, 27, 34, 0.85); border: 1px solid rgba(255, 255, 255, 0.12); border-radius: 20px; padding: 40px 32px; text-align: center; box-shadow: 0 20px 50px rgba(0, 0, 0, 0.6); }
    h1 { font-size: 22px; font-weight: 800; color: #fff; margin-bottom: 12px; }
    p { font-size: 15px; color: #8b949e; line-height: 1.6; }
  </style>
</head>
<body>
  <div class="container">
    <h1>Reinstalando a extensão do Chronos no $browserName…</h1>
    <p>Se o navegador não abrir automaticamente em alguns segundos, abra o aplicativo Chronos, acesse a aba de extensões e clique em reinstalar para o $browserName.</p>
  </div>
</body>
</html>''');
    await res.close();
  }

  static Future<void> _handleNeutralPage(HttpResponse res) async {
    res.statusCode = HttpStatus.ok;
    res.headers.contentType = ContentType.html;
    res.write('''<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Aba Segura - Chronos</title>
  <style>
    * { box-sizing: border-box; margin: 0; padding: 0; }
    body { background: radial-gradient(circle at 50% 20%, #1a1e24 0%, #0d1117 80%, #080a0d 100%); color: #e6edf3; font-family: system-ui, -apple-system, sans-serif; min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; }
    .container { max-width: 520px; width: 100%; background: rgba(22, 27, 34, 0.85); border: 1px solid rgba(255, 255, 255, 0.12); border-radius: 20px; padding: 40px 32px; text-align: center; box-shadow: 0 20px 50px rgba(0, 0, 0, 0.6); }
    h1 { font-size: 24px; font-weight: 800; color: #fff; margin-bottom: 12px; }
    p { font-size: 15px; color: #8b949e; line-height: 1.6; }
  </style>
</head>
<body>
  <div class="container">
    <h1>Você saiu da página bloqueada</h1>
    <p>Não havia uma página anterior nesta aba. Você pode fechar esta guia ou digitar outro endereço na barra do navegador.</p>
  </div>
</body>
</html>''');
    await res.close();
  }

  static String _extractHostFromUrl(String rawUrl) {
    final trimmed = rawUrl.trim();
    if (trimmed.isEmpty) return '';
    try {
      final parsed = Uri.parse(trimmed);
      final host = parsed.host.trim().replaceFirst(RegExp(r'^www\.', caseSensitive: false), '');
      if (host.contains('.') && !host.contains(RegExp(r'\s'))) {
        return host;
      }
    } catch (_) {}
    return '';
  }

  static Future<void> _handleBlockedPage(HttpRequest request, HttpResponse res) async {
    final query = request.uri.queryParameters;
    final entityId = query['entity'] ?? query['entityId'] ?? '';
    final siteParam = (query['site'] ?? '').trim();
    final ruleParam = (query['rule'] ?? query['name'] ?? '').trim();
    final originalUrl = query['url'] ?? '';
    final customReason = (query['reason'] ?? '').trim();
    final urlHost = _extractHostFromUrl(originalUrl);

    List<SiteStatusDto> sites = const [];
    try {
      sites = await getAllSiteRulesStatus();
    } catch (_) {}
    SiteStatusDto? currentRule;

    final isFilterGuardBlock =
        entityId == 'filter_guard' || customReason == 'filter_unsupported';
    final isFocusParam = customReason.toLowerCase() == 'focus';
    if (!isFilterGuardBlock &&
        entityId != 'launcher_filter' &&
        entityId != 'adult_filter' &&
        entityId.isNotEmpty) {
      currentRule = sites.cast<SiteStatusDto?>().firstWhere(
        (s) => s?.entityId.toLowerCase() == entityId.toLowerCase(),
        orElse: () => null,
      );
    }

    final lookupTarget = siteParam.isNotEmpty ? siteParam : urlHost;
    if (!isFilterGuardBlock &&
        entityId != 'launcher_filter' &&
        entityId != 'adult_filter' &&
        currentRule == null &&
        lookupTarget.isNotEmpty) {
      currentRule = _findMatchedSiteRule(sites, lookupTarget, '');
    }

    final isAdultBlock = entityId == 'adult_filter';
    final ruleName = isFilterGuardBlock
        ? ruleParam
        : ((currentRule?.displayName ?? '').trim().isNotEmpty
            ? currentRule!.displayName.trim()
            : ruleParam);
    final displayName = isAdultBlock
        ? 'Conteúdo adulto'
        : (isFilterGuardBlock
            ? (ruleParam.isNotEmpty
                ? ruleParam
                : (siteParam.isNotEmpty
                    ? siteParam
                    : (urlHost.isNotEmpty ? urlHost : 'Serviço')))
            : (siteParam.isNotEmpty
                ? siteParam
                : (urlHost.isNotEmpty
                    ? urlHost
                    : (ruleName.isNotEmpty
                        ? ruleName
                        : (entityId.isNotEmpty && entityId != 'launcher_filter'
                            ? entityId
                            : 'Jogo / Conteúdo Filtrado')))));
    final activeEntityId = isFilterGuardBlock
        ? 'filter_guard'
        : (currentRule?.entityId ?? (entityId.isNotEmpty ? entityId : 'youtube'));
    final isLauncherBlock = !isFilterGuardBlock &&
        !isAdultBlock &&
        !isFocusParam &&
        (entityId == 'launcher_filter' || customReason.isNotEmpty);
    var isCompletelyBlocked = false;
    var isGuardianManaged = false;
    if (!isAdultBlock && !isLauncherBlock && !isFilterGuardBlock && currentRule != null) {
      try {
        final allRules = await getAllRules();
        final matched = allRules.cast<RuleItemDto?>().firstWhere(
          (r) => r?.entityId.toLowerCase() == activeEntityId.toLowerCase(),
          orElse: () => null,
        );
        isCompletelyBlocked = matched?.isBlockedCompletely ?? false;
      } catch (_) {}
      try {
        final managedIds = await getGuardianManagedRuleIds();
        isGuardianManaged = managedIds.any(
          (id) => id.toLowerCase() == activeEntityId.toLowerCase(),
        );
      } catch (_) {}
    }
    final pomo = (!isFilterGuardBlock && !isAdultBlock && !isLauncherBlock)
        ? await _pomodoroFocusState()
        : (active: false, endsAtUtc: null);
    final isFocusBlock = isFocusParam ||
        (!isFilterGuardBlock &&
            !isAdultBlock &&
            !isLauncherBlock &&
            !isCompletelyBlocked &&
            pomo.active);
    final focusEndTimeText =
        (isFocusBlock && pomo.endsAtUtc != null) ? _formatLocalHhmm(pomo.endsAtUtc!) : null;
    final dailyQuota = isAdultBlock
        ? 'Filtro +18 (sites adultos)'
        : (isFilterGuardBlock
            ? 'Filtro sem suporte neste navegador'
            : (isLauncherBlock
                ? 'Filtro de Conteúdo (Steam API / Launchers)'
                : (currentRule != null ? _formatMinutes(currentRule.dailyQuotaSeconds) : 'Limite diário')));
    final tokensLeft = currentRule?.emergencyTokensRemaining ?? 2;

    // BP-6-W: igual à /blocked do Rust (local_api.rs:3497-3512): registra a tentativa e mostra o total de hoje.
    var attemptsToday = 0;
    if (!_androidServer && currentRule != null && !isAdultBlock && !isFilterGuardBlock) {
      final attemptEntity = siteParam.isNotEmpty
          ? siteParam
          : (originalUrl.isNotEmpty ? originalUrl : currentRule.entityId);
      try {
        await recordOpenAttempt(entity: attemptEntity, ruleId: currentRule.entityId, kind: 'blocked');
        attemptsToday = (await getTodayAttemptsCount(ruleIdOrEntity: currentRule.entityId)).toInt();
      } catch (_) {}
    }

    final html = _generateBlockedHtml(
      attemptsToday: attemptsToday,
      displayName: displayName,
      entityId: activeEntityId,
      site: siteParam.isNotEmpty ? siteParam : displayName,
      ruleName: ruleName,
      originalUrl: originalUrl,
      dailyQuotaText: dailyQuota,
      emergencyTokens: tokensLeft,
      customReason: customReason,
      readOnly: _requireAuth,
      isCompletelyBlocked: isCompletelyBlocked,
      isGuardianManaged: isGuardianManaged,
      isFocusBlock: isFocusBlock,
      focusEndTimeText: focusEndTimeText,
    );

    res.statusCode = HttpStatus.ok;
    res.headers.contentType = ContentType.html;
    res.write(html);
    await res.close();
  }

  static String _escapeHtml(String input) => input
      .replaceAll('&', '&amp;')
      .replaceAll('<', '&lt;')
      .replaceAll('>', '&gt;')
      .replaceAll('"', '&quot;')
      .replaceAll("'", '&#39;');

  @visibleForTesting
  static String jsonForScript(String value) => jsonEncode(value)
      .replaceAll('<', r'\u003c')
      .replaceAll('>', r'\u003e')
      .replaceAll('&', r'\u0026')
      .replaceAll('\u2028', r'\u2028')
      .replaceAll('\u2029', r'\u2029');

  static String _formatMinutes(int seconds) {
    final h = seconds ~/ 3600;
    final m = (seconds % 3600) ~/ 60;
    if (h > 0) {
      return '${h}h ${m > 0 ? '${m}m' : ''}';
    }
    return '${m}m';
  }

  @visibleForTesting
  static String generateBlockedHtmlForTest({
    required String displayName,
    required String entityId,
    required String site,
    String ruleName = '',
    required String originalUrl,
    required String dailyQuotaText,
    required int emergencyTokens,
    String customReason = '',
    bool readOnly = false,
    bool isCompletelyBlocked = false,
    bool isGuardianManaged = false,
    bool? isAndroid,
    bool isFocusBlock = false,
    String? focusEndTimeText,
  }) =>
      _generateBlockedHtml(
        displayName: displayName,
        entityId: entityId,
        site: site,
        ruleName: ruleName,
        originalUrl: originalUrl,
        dailyQuotaText: dailyQuotaText,
        emergencyTokens: emergencyTokens,
        customReason: customReason,
        readOnly: readOnly,
        isCompletelyBlocked: isCompletelyBlocked,
        isGuardianManaged: isGuardianManaged,
        isAndroid: isAndroid,
        isFocusBlock: isFocusBlock,
        focusEndTimeText: focusEndTimeText,
      );

  static String _generateBlockedHtml({
    required String displayName,
    required String entityId,
    required String site,
    String ruleName = '',
    required String originalUrl,
    required String dailyQuotaText,
    required int emergencyTokens,
    String customReason = '',
    bool readOnly = false,
    bool isCompletelyBlocked = false,
    bool isGuardianManaged = false,
    bool? isAndroid,
    bool isFocusBlock = false,
    String? focusEndTimeText,
    int attemptsToday = 0,
  }) {
    final androidPlatform = isAndroid ?? Platform.isAndroid;
    final safeDisplayName = _escapeHtml(displayName);
    final safeDailyQuota = _escapeHtml(dailyQuotaText);
    final safeReason = _escapeHtml(customReason.trim());
    final trimmedRule = ruleName.trim();
    final isAdultBlock = entityId == 'adult_filter';
    final showRuleRow = !isAdultBlock &&
        trimmedRule.isNotEmpty &&
        trimmedRule.toLowerCase() != displayName.trim().toLowerCase();
    final safeRuleName = _escapeHtml(trimmedRule);
    final isFilterGuardBlock =
        entityId == 'filter_guard' || customReason == 'filter_unsupported';
    final isFocus = !isFilterGuardBlock &&
        !isAdultBlock &&
        entityId != 'launcher_filter' &&
        (isFocusBlock || customReason.trim().toLowerCase() == 'focus');
    final isLauncherBlock = !isFilterGuardBlock &&
        !isAdultBlock &&
        !isFocus &&
        (entityId == 'launcher_filter' || customReason.isNotEmpty);
    final badgeLabel = isFilterGuardBlock
        ? 'Filtro sem suporte neste navegador'
        : (isAdultBlock
            ? 'Filtro de Conteúdo Adulto'
            : (isLauncherBlock
                ? 'Filtro de Jogos &amp; Launchers'
                : (isFocus
                    ? 'Modo Foco (Pomodoro)'
                    : (isCompletelyBlocked ? 'Bloqueio Total' : 'Limite de Tempo Esgotado'))));
    final headlineLabel = isFilterGuardBlock
        ? 'O filtro do $safeDisplayName está ligado'
        : (isAdultBlock
            ? 'Conteúdo Adulto Bloqueado'
            : (isLauncherBlock ? 'Conteúdo de Jogo Bloqueado' : 'Site Indisponível'));
    final msgHtml = isFilterGuardBlock
        ? 'Este navegador não permite aplicar os filtros de conteúdo do <span class="site-target">$safeDisplayName</span>.'
        : (isAdultBlock
            ? 'Esta página foi bloqueada pelo filtro de conteúdo adulto: <strong>${safeReason.isNotEmpty ? safeReason : 'Conteúdo adulto'}</strong>.'
            : (isFocus
                ? 'O site <span class="site-target">$safeDisplayName</span> fica bloqueado até o fim do foco.'
                : (isLauncherBlock
                    ? 'O conteúdo <span class="site-target">$safeDisplayName</span> (loja, página do jogo, guias, discussões ou artworks) foi bloqueado: <strong>${safeReason.isNotEmpty ? safeReason : 'Filtro de launcher ativo'}</strong>.'
                    : (isCompletelyBlocked
                        ? 'O site <span class="site-target">$safeDisplayName</span> está em bloqueio total.'
                        : 'O site <span class="site-target">$safeDisplayName</span> não está disponível pois o seu tempo de tela diário acabou.'))));
    final releaseText = isFocus
        ? ((focusEndTimeText != null && focusEndTimeText.trim().isNotEmpty)
            ? '${_escapeHtml(focusEndTimeText.trim())} (fim do foco)'
            : 'Fim do foco')
        : 'Amanhã à meia-noite (00:00)';
    return '''<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>${isFilterGuardBlock ? 'Filtro Sem Suporte Neste Navegador - Chronos' : (isAdultBlock ? 'Conteúdo Adulto Bloqueado - Chronos' : 'Site Indisponível - Chronos')}</title>
  <style>
    * {
      box-sizing: border-box;
      margin: 0;
      padding: 0;
    }
    body {
      background: radial-gradient(circle at 50% 20%, #1a1e24 0%, #0d1117 80%, #080a0d 100%);
      color: #e6edf3;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
      min-height: 100vh;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      padding: 24px;
      line-height: 1.5;
    }
    .container {
      max-width: 620px;
      width: 100%;
      background: rgba(22, 27, 34, 0.85);
      border: 1px solid rgba(248, 81, 73, 0.35);
      border-radius: 20px;
      padding: 44px 36px;
      text-align: center;
      box-shadow: 0 20px 50px rgba(0, 0, 0, 0.6), 0 0 40px rgba(248, 81, 73, 0.12);
      backdrop-filter: blur(12px);
      animation: fadeIn 0.4s ease-out;
    }
    @keyframes fadeIn {
      from { opacity: 0; transform: translateY(16px); }
      to { opacity: 1; transform: translateY(0); }
    }
    .icon-box {
      width: 90px;
      height: 90px;
      margin: 0 auto 24px;
      background: rgba(248, 81, 73, 0.12);
      border: 2px solid #f85149;
      border-radius: 50%;
      display: flex;
      align-items: center;
      justify-content: center;
      box-shadow: 0 0 30px rgba(248, 81, 73, 0.25);
    }
    .icon-box svg {
      width: 48px;
      height: 48px;
      fill: #f85149;
    }
    .badge {
      display: inline-block;
      background: rgba(248, 81, 73, 0.2);
      color: #ff7b72;
      font-size: 12px;
      font-weight: 700;
      letter-spacing: 1.2px;
      text-transform: uppercase;
      padding: 6px 14px;
      border-radius: 20px;
      border: 1px solid rgba(248, 81, 73, 0.4);
      margin-bottom: 16px;
    }
    h1 {
      font-size: 28px;
      font-weight: 800;
      color: #ffffff;
      margin-bottom: 12px;
      letter-spacing: -0.5px;
    }
    .site-target {
      color: #f85149;
      font-weight: 800;
    }
    p.message {
      font-size: 16px;
      color: #8b949e;
      margin-bottom: 28px;
    }
    .card-info {
      background: rgba(13, 17, 23, 0.7);
      border: 1px solid rgba(255, 255, 255, 0.08);
      border-radius: 14px;
      padding: 18px 20px;
      margin-bottom: 28px;
      text-align: left;
    }
    .info-row {
      display: flex;
      justify-content: space-between;
      align-items: center;
      padding: 8px 0;
      border-bottom: 1px solid rgba(255, 255, 255, 0.05);
      font-size: 14px;
    }
    .info-row:last-child {
      border-bottom: none;
    }
    .info-label {
      color: #8b949e;
      display: flex;
      align-items: center;
      gap: 8px;
    }
    .info-value {
      font-weight: 600;
      color: #e6edf3;
    }
    .token-section {
      background: rgba(210, 153, 34, 0.1);
      border: 1px solid rgba(210, 153, 34, 0.3);
      border-radius: 14px;
      padding: 18px 20px;
      margin-bottom: 26px;
    }
    .token-text {
      font-size: 14px;
      color: #d29922;
      margin-bottom: 12px;
      font-weight: 500;
    }
    .btn-token {
      background: linear-gradient(135deg, #d29922 0%, #b07d12 100%);
      color: #000000;
      font-size: 14px;
      font-weight: 700;
      border: none;
      padding: 12px 24px;
      border-radius: 10px;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      gap: 8px;
      transition: all 0.2s ease;
      box-shadow: 0 4px 14px rgba(210, 153, 34, 0.3);
    }
    .btn-token:hover:not(:disabled) {
      transform: translateY(-2px);
      box-shadow: 0 6px 20px rgba(210, 153, 34, 0.45);
      filter: brightness(1.1);
    }
    .btn-token:disabled {
      opacity: 0.6;
      cursor: not-allowed;
    }
    .quote-box {
      font-style: italic;
      font-size: 13px;
      color: #58a6ff;
      margin-top: 10px;
    }
    .footer {
      margin-top: 24px;
      font-size: 12px;
      color: #484f58;
    }
    .status-msg {
      margin-top: 10px;
      font-size: 13px;
      font-weight: 600;
      display: none;
    }
    .btn-back { display: inline-block; margin-bottom: 22px; background: transparent; color: #e6edf3; font-size: 15px; font-weight: 700; border: 1px solid rgba(255,255,255,0.25); padding: 11px 26px; border-radius: 10px; cursor: pointer; }
  </style>
</head>
<body>

  <div class="container">
    <div class="icon-box">
      <!-- Shield / Hourglass Icon -->
      <svg viewBox="0 0 24 24">
        <path d="M12 2L3 5v6c0 5.55 3.84 10.74 9 12 5.16-1.26 9-6.45 9-12V5l-9-3zm0 10.99h7c-.53 4.12-3.28 7.79-7 8.94V12H5V6.3l7-2.33v8.02z"/>
      </svg>
    </div>

    <div class="badge">$badgeLabel</div>
    <h1>$headlineLabel</h1>
    <p class="message">
      $msgHtml
    </p>

    <div class="card-info">
      ${(!isLauncherBlock && !isFilterGuardBlock && showRuleRow) ? '''<div class="info-row">
        <span class="info-label">Regra ativa:</span>
        <span class="info-value">$safeRuleName</span>
      </div>''' : ''}
      ${(attemptsToday > 0 && !isAdultBlock) ? '''<div class="info-row">
        <span class="info-label">Tentativas hoje:</span>
        <span class="info-value" style="color:#ff7b72;">Você tentou abrir $safeDisplayName $attemptsToday× hoje</span>
      </div>''' : ''}
      ${(isCompletelyBlocked && !isFocus) ? '' : '''<div class="info-row">
        <span class="info-label">
          <svg width="16" height="16" viewBox="0 0 24 24" fill="#8b949e"><path d="M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 18c-4.41 0-8-3.59-8-8s3.59-8 8-8 8 3.59 8 8-3.59 8-8 8zm.5-13H11v6l5.25 3.15.75-1.23-4.5-2.67z"/></svg>
          ${isFilterGuardBlock ? 'Motivo:' : (isLauncherBlock ? 'Regra ativa:' : 'Tempo de tela diário configurado:')}
        </span>
        <span class="info-value">$safeDailyQuota</span>
      </div>'''}
      ${(isLauncherBlock || isFilterGuardBlock || (isCompletelyBlocked && !isFocus)) ? '' : '''<div class="info-row">
        <span class="info-label">
          <svg width="16" height="16" viewBox="0 0 24 24" fill="#8b949e"><path d="M18 1c-2.76 0-5 2.24-5 5v2H4c-1.1 0-2 .9-2 2v10c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V10c0-1.1-.9-2-2-2h-1V6c0-2.76-2.24-5-5-5zm0 2c1.66 0 3 1.34 3 3v2h-6V6c0-1.66 1.34-3 3-3zm-6 12.72V17h2v-1.28c.6-.35 1-.99 1-1.72 0-1.1-.9-2-2-2s-2 .9-2 2c0 .73.4 1.37 1 1.72z"/></svg>
          Próxima liberação:
        </span>
        <span class="info-value">$releaseText</span>
      </div>'''}
      <div class="info-row">
        <span class="info-label">
          <svg width="16" height="16" viewBox="0 0 24 24" fill="#8b949e"><path d="M12 1L3 5v6c0 5.55 3.84 10.74 9 12 5.16-1.26 9-6.45 9-12V5l-9-3z"/></svg>
          Status de segurança:
        </span>
        <span class="info-value" style="color: #3fb950;">Bloqueio Ativo pelo Chronos</span>
      </div>
    </div>

    ${isFilterGuardBlock ? (androidPlatform ? '''
    <div class="token-section" style="border-color: rgba(255,255,255,0.1); background: rgba(255,255,255,0.03);">
      <div class="token-text" style="color: #8b949e; margin-bottom: 0;">
        Abra este serviço em um navegador compatível com a extensão do Chronos ou no <strong>Navegador focado</strong> (ou desative todos os filtros do serviço para liberar aqui).
      </div>
    </div>
    ''' : '''
    <div class="token-section" style="border-color: rgba(255,255,255,0.1); background: rgba(255,255,255,0.03);">
      <div class="token-text" style="color: #8b949e; margin-bottom: 0;">
        Para abrir $safeDisplayName, use um navegador com a extensão do Chronos (Chrome, Edge, Firefox…) ou desative os filtros do serviço para liberar aqui.
      </div>
    </div>
    ''') : (isAdultBlock ? '''
    <div class="token-section" style="border-color: rgba(255,255,255,0.1); background: rgba(255,255,255,0.03);">
      <div class="token-text" style="color: #8b949e; margin-bottom: 0;">
        Tokens de emergência não liberam conteúdo adulto. Se esta página foi bloqueada por engano, adicione-a às <strong>Exceções</strong> do Filtro de Conteúdo Adulto (Anti-Burla deve estar desativado).
      </div>
    </div>
    ''' : (isLauncherBlock ? '''
    <div class="token-section" style="border-color: rgba(255,255,255,0.1); background: rgba(255,255,255,0.03);">
      <div class="token-text" style="color: #8b949e; margin-bottom: 0;">
        Para liberar este conteúdo, remova a tag ou nome correspondente nas configurações de <strong>Launchers &amp; Jogos</strong> (Anti-Burla deve estar desativado).
      </div>
    </div>
    ''' : (isFocus ? '''
    <div class="token-section" style="border-color: rgba(255,255,255,0.1); background: rgba(255,255,255,0.03);">
      <div class="token-text" style="color: #8b949e; margin-bottom: 0;">
        Durante o Modo Foco (Pomodoro), tokens de emergência não liberam este site.
      </div>
    </div>
    ''' : (isGuardianManaged ? '''
    <div class="token-section" style="border-color: rgba(255,255,255,0.1); background: rgba(255,255,255,0.03);">
      <div class="token-text" style="color: #8b949e; margin-bottom: 0;">
        Regras do responsável não aceitam token de emergência.
      </div>
    </div>
    ''' : (isCompletelyBlocked ? '''
    <div class="token-section" style="border-color: rgba(255,255,255,0.1); background: rgba(255,255,255,0.03);">
      <div class="token-text" style="color: #8b949e; margin-bottom: 0;">
        Esta regra está em bloqueio total e não pode usar token de emergência.
      </div>
    </div>
    ''' : (emergencyTokens > 0 ? (readOnly ? '''
    <div class="token-section">
      <div class="token-text" style="margin-bottom: 0;">
        Você possui <strong>$emergencyTokens token(s)</strong> de emergência disponíveis este mês. Para ativar, abra o aplicativo Chronos ou use a extensão pareada.
      </div>
    </div>
    ''' : '''
    <div class="token-section">
      <div class="token-text">
        Você possui <strong>$emergencyTokens token(s)</strong> de emergência disponíveis este mês.
      </div>
      <button id="btn-token" class="btn-token" onclick="consumeToken(entityId)">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor"><path d="M13 3h-2v10h2V3zm4.83 2.17l-1.42 1.42A6.92 6.92 0 0 1 19 12c0 3.87-3.13 7-7 7s-7-3.13-7-7c0-2.05.88-3.9 2.29-5.18L5.87 5.4C4.1 6.99 3 9.35 3 12c0 4.97 4.03 9 9 9s9-4.03 9-9c0-2.65-1.1-5.01-2.87-6.6z"/></svg>
        Usar Token de Emergência (+1h)
      </button>
      <div id="status-msg" class="status-msg"></div>
    </div>
    ''') : '''
    <div class="token-section" style="border-color: rgba(255,255,255,0.1); background: rgba(255,255,255,0.03);">
      <div class="token-text" style="color: #8b949e; margin-bottom: 0;">
        Nenhum token de emergência restante para este mês.
      </div>
    </div>
    '''))))))}

    <button id="btn-back" class="btn-back" onclick="chronosGoBack()">← Voltar</button>

    <div class="quote-box">
      "O foco no presente constrói a disciplina do amanhã."
    </div>

    <div class="footer">
      Chronos Focus Engine • Offline-first Productivity Guard
    </div>
  </div>

  <script>
    const originalUrl = ${jsonForScript(originalUrl)};
    const entityId = ${jsonForScript(entityId)};
    const displayName = ${jsonForScript(displayName)};
    const isLauncherBlock = ${isLauncherBlock ? 'true' : 'false'};
    const isFilterGuard = ${isFilterGuardBlock ? 'true' : 'false'};
    const readOnly = ${readOnly ? 'true' : 'false'};
    // BLOCK-PAGE: "Voltar" leva à página anterior ao site bloqueado com 1 toque (sem página vazia).
    (function () {
      var KEY = 'chronosBlockedLeftAt';
      var isReload = false;
      var leavingBack = false;
      var currentTarget = originalUrl || entityId;
      try {
        var nav = performance.getEntriesByType('navigation')[0];
        isReload = !!nav && nav.type === 'reload';
      } catch (_) {}
      function leaveGuardWithoutHistory() {
        leavingBack = true;
        try { window.close(); } catch (_) {}
        try { window.location.replace('/neutral'); } catch (_) {}
      }
      function leaveToPrevious(steps) {
        if (history.length > steps) {
          leavingBack = true;
          history.go(-steps);
          return;
        }
        if (isFilterGuard) {
          leaveGuardWithoutHistory();
        }
      }
      // via=nav: o Chronos levou a aba do site para cá (o site ficou no histórico): pula os dois.
      var viaNav = /[?&]via=nav(&|\$)/.test(location.search);
      window.chronosGoBack = function () {
        try { sessionStorage.removeItem(KEY); } catch (_) {}
        leaveToPrevious(viaNav ? 2 : 1);
      };
      try {
        var rawLeft = sessionStorage.getItem(KEY);
        if (rawLeft) {
          sessionStorage.removeItem(KEY);
          var parsedLeft = JSON.parse(rawLeft);
          var leftAt = Number(parsedLeft && parsedLeft.at ? parsedLeft.at : 0);
          var leftTarget = (parsedLeft && parsedLeft.target) || '';
          var fromBlockPage = document.referrer && document.referrer.indexOf(location.origin + '/blocked') === 0;
          if (!isReload && !fromBlockPage && leftAt && Date.now() - leftAt < 5000 && (!leftTarget || leftTarget === currentTarget)) {
            leaveToPrevious(viaNav ? 2 : 1);
          }
        }
      } catch (_) {}
      window.addEventListener('pagehide', function () {
        if (leavingBack) return;
        try { sessionStorage.setItem(KEY, JSON.stringify({ at: Date.now(), target: currentTarget })); } catch (_) {}
      });
    })();

    async function consumeToken(id) {
      if (readOnly) return;
      const btn = document.getElementById('btn-token');
      const status = document.getElementById('status-msg');
      if (!btn) return;

      btn.disabled = true;
      btn.innerText = 'Ativando token...';
      if (status) {
        status.style.display = 'block';
        status.style.color = '#d29922';
        status.innerText = 'Processando liberação de emergência...';
      }

      try {
        const resp = await fetch('/api/emergency-token?entityId=' + encodeURIComponent(id), {
          method: 'POST'
        });
        const data = await resp.json();

        if (data.success) {
          if (status) {
            status.style.color = '#3fb950';
            status.innerText = '✓ Token ativado com sucesso! +1h concedida. Retornando ao site...';
          }
          setTimeout(() => {
            if (originalUrl && originalUrl.startsWith('http')) {
              window.location.href = originalUrl;
            } else {
              window.location.reload();
            }
          }, 1500);
        } else {
          btn.disabled = false;
          btn.innerText = 'Usar Token de Emergência (+1h)';
          if (status) {
            status.style.color = '#f85149';
            status.innerText = data.message || 'Falha ao ativar token.';
          }
        }
      } catch (err) {
        btn.disabled = false;
        btn.innerText = 'Usar Token de Emergência (+1h)';
        if (status) {
          status.style.color = '#f85149';
          status.innerText = 'Erro de conexão com o Chronos Daemon.';
        }
      }
    }

    // Polling a cada 5 segundos: se a regra for desbloqueada no app, recarrega o site original
    setInterval(async () => {
      try {
${readOnly ? '''        if (isFilterGuard) {
          const res = await fetch('/blocked/state?entity=filter_guard&url=' + encodeURIComponent(originalUrl || displayName));
          const data = await res.json();
          if (data && data.blocked === false && originalUrl && originalUrl.startsWith('http')) {
            window.location.href = originalUrl;
          }
          return;
        }
        const entityQuery = entityId ? '&entity=' + encodeURIComponent(entityId) : '';
        const res = await fetch('/blocked/state?url=' + encodeURIComponent(originalUrl || entityId) + entityQuery);
        const data = await res.json();
        if (data && data.blocked === false) {
          if (originalUrl && originalUrl.startsWith('http')) {
            window.location.href = originalUrl;
          }
        }''' : '''        if (isFilterGuard) {
          const res = await fetch('/api/check?from=blockpage&entity=filter_guard&url=' + encodeURIComponent(originalUrl || displayName));
          const data = await res.json();
          if (data && data.blocked === false && originalUrl && originalUrl.startsWith('http')) {
            window.location.href = originalUrl;
          }
          return;
        }
        if (isLauncherBlock) {
          const res = await fetch('/api/launchers/resolve', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ items: [{ id: 'self', url: originalUrl, title: displayName }] })
          });
          const data = await res.json();
          const item = data && Array.isArray(data.results) ? data.results[0] : null;
          if (item && item.blocked === false && originalUrl && originalUrl.startsWith('http')) {
            window.location.href = originalUrl;
          }
          return;
        }
        const res = await fetch('/api/check?from=blockpage&url=' + encodeURIComponent(originalUrl || entityId));
        const data = await res.json();
        if (data && data.blocked === false) {
          if (originalUrl && originalUrl.startsWith('http')) {
            window.location.href = originalUrl;
          }
        }'''}
      } catch (_) {}
    }, 5000);
  </script>
</body>
</html>''';
  }
}

class _LauncherResolveItem {
  _LauncherResolveItem({
    required this.id,
    required this.url,
    required this.title,
    required this.appId,
    required this.siteTags,
    required this.isSearchQuery,
  });

  final String id;
  final String url;
  final String title;
  final int? appId;
  final List<String> siteTags;
  final bool isSearchQuery;
  LauncherGameDto? meta;
  bool lookupFailed = false;
}
