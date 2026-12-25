import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';

import 'platform_services.dart';

class AndroidBrowserSpec {
  final String id;
  final String name;
  final String family;
  final String packageName;

  const AndroidBrowserSpec({
    required this.id,
    required this.name,
    required this.family,
    required this.packageName,
  });
}

class AndroidPlatformException implements Exception {
  final String message;
  const AndroidPlatformException(this.message);

  @override
  String toString() => 'AndroidPlatformException: $message';
}

class AndroidInstalledApp {
  final String name;
  final String packageName;
  final Uint8List? iconBytes;

  const AndroidInstalledApp({
    required this.name,
    required this.packageName,
    this.iconBytes,
  });
}

class AndroidGrayscaleStatus {
  /// `'daltonizer'`, `'overlay'`, or `'unavailable'`.
  final String mode;
  final bool isApproximation;
  final bool hasWriteSecureSettings;
  final bool isDeviceOwner;
  final bool accessibilityActive;

  const AndroidGrayscaleStatus({
    required this.mode,
    required this.isApproximation,
    required this.hasWriteSecureSettings,
    required this.isDeviceOwner,
    required this.accessibilityActive,
  });
}

/// Android implementation of [PlatformServices] communicating with Kotlin
/// native services over the `chronos/platform` [MethodChannel] and
/// `chronos/platform/events` [EventChannel].
class AndroidPlatformServices extends PlatformServices {
  static const String channelName = 'chronos/platform';
  static const String eventChannelName = 'chronos/platform/events';
  static const String siteEventChannelName = 'chronos/platform/site_events';
  static const String systemEventChannelName = 'chronos/platform/system_events';

  static const List<AndroidBrowserSpec> knownBrowserSpecs = [
    AndroidBrowserSpec(
      id: 'chrome',
      name: 'Google Chrome',
      family: 'chromium',
      packageName: 'com.android.chrome',
    ),
    AndroidBrowserSpec(
      id: 'chrome-beta',
      name: 'Google Chrome Beta',
      family: 'chromium',
      packageName: 'com.chrome.beta',
    ),
    AndroidBrowserSpec(
      id: 'chrome-dev',
      name: 'Google Chrome Dev',
      family: 'chromium',
      packageName: 'com.chrome.dev',
    ),
    AndroidBrowserSpec(
      id: 'chrome-canary',
      name: 'Google Chrome Canary',
      family: 'chromium',
      packageName: 'com.chrome.canary',
    ),
    AndroidBrowserSpec(
      id: 'chromium',
      name: 'Chromium',
      family: 'chromium',
      packageName: 'org.chromium.chrome',
    ),
    AndroidBrowserSpec(
      id: 'brave',
      name: 'Brave Browser',
      family: 'chromium',
      packageName: 'com.brave.browser',
    ),
    AndroidBrowserSpec(
      id: 'edge',
      name: 'Microsoft Edge',
      family: 'chromium',
      packageName: 'com.microsoft.emmx',
    ),
    AndroidBrowserSpec(
      id: 'samsung',
      name: 'Samsung Internet',
      family: 'chromium',
      packageName: 'com.sec.android.app.sbrowser',
    ),
    AndroidBrowserSpec(
      id: 'vivaldi',
      name: 'Vivaldi',
      family: 'chromium',
      packageName: 'com.vivaldi.browser',
    ),
    AndroidBrowserSpec(
      id: 'opera',
      name: 'Opera',
      family: 'chromium',
      packageName: 'com.opera.browser',
    ),
    AndroidBrowserSpec(
      id: 'firefox',
      name: 'Firefox',
      family: 'firefox',
      packageName: 'org.mozilla.firefox',
    ),
    AndroidBrowserSpec(
      id: 'firefox-beta',
      name: 'Firefox Beta',
      family: 'firefox',
      packageName: 'org.mozilla.firefox_beta',
    ),
    AndroidBrowserSpec(
      id: 'fenix',
      name: 'Firefox Nightly',
      family: 'firefox',
      packageName: 'org.mozilla.fenix',
    ),
    AndroidBrowserSpec(
      id: 'firefox-focus',
      name: 'Firefox Focus',
      family: 'firefox',
      packageName: 'org.mozilla.focus',
    ),
    AndroidBrowserSpec(
      id: 'iceraven',
      name: 'Iceraven',
      family: 'firefox',
      packageName: 'io.github.forkmaintainers.iceraven',
    ),
    AndroidBrowserSpec(
      id: 'mull',
      name: 'Mull',
      family: 'firefox',
      packageName: 'us.spotco.fennec_dos',
    ),
    AndroidBrowserSpec(
      id: 'waterfox',
      name: 'Waterfox',
      family: 'firefox',
      packageName: 'net.waterfox.android.release',
    ),
  ];

  static Stream<Map<String, dynamic>>? _sharedSystemEventsStream;

  final MethodChannel _channel;
  final EventChannel _eventChannel;
  final EventChannel _siteEventChannel;
  final EventChannel _systemEventChannel;
  final bool _useDefaultSystemEventChannel;

  AndroidPlatformServices({
    MethodChannel? channel,
    EventChannel? eventChannel,
    EventChannel? siteEventChannel,
    EventChannel? systemEventChannel,
  })  : _channel = channel ?? const MethodChannel(channelName),
        _eventChannel = eventChannel ?? const EventChannel(eventChannelName),
        _siteEventChannel = siteEventChannel ?? const EventChannel(siteEventChannelName),
        _systemEventChannel =
            systemEventChannel ?? const EventChannel(systemEventChannelName),
        _useDefaultSystemEventChannel = systemEventChannel == null;

  @override
  String get name => 'android';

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
      final ok = await _channel.invokeMethod<bool>('sendNotification', {
        'title': title,
        'body': body,
        'urgency': urgency,
        'expireTimeMs': expireTimeMs,
        'appName': appName,
        'tag': ?tag,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> isDoNotDisturbOn() async {
    try {
      final dnd = await _channel.invokeMethod<bool>('isDoNotDisturbOn');
      return dnd ?? false;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> openUrl(String url) async {
    final trimmed = url.trim();
    if (trimmed.isEmpty) return false;
    try {
      final ok = await _channel.invokeMethod<bool>('openUrl', {'url': trimmed});
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Opens the system installer for an APK in the app's cache folder. `false` = it could not be opened.
  Future<bool> installApk(String path) async {
    try {
      return await _channel.invokeMethod<bool>('installApk', {'path': path}) ?? false;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> openFile(String path) async {
    final trimmed = path.trim();
    if (trimmed.isEmpty) return false;
    try {
      final ok = await _channel.invokeMethod<bool>('openFile', {'path': trimmed});
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  }) async {
    try {
      final raw = await _channel.invokeMethod<List<dynamic>>('detectInstalledBrowsers');
      if (raw == null) return const [];
      final detected = <DetectedBrowser>[];
      for (final entry in raw) {
        if (entry is String) {
          final spec = _findSpecByPackage(entry);
          if (spec != null) {
            detected.add(DetectedBrowser(
              id: spec.id,
              name: spec.name,
              family: spec.family,
              executable: spec.packageName,
              configDir: '',
              isConfigured: true,
            ));
          } else if (entry.isNotEmpty) {
            detected.add(DetectedBrowser(
              id: entry,
              name: entry,
              family: entry.contains('mozilla') || entry.contains('firefox') ? 'firefox' : 'chromium',
              executable: entry,
              configDir: '',
              isConfigured: true,
            ));
          }
        } else if (entry is Map) {
          final map = Map<String, dynamic>.from(entry);
          final pkg = (map['packageName'] ?? map['executable'] ?? '').toString();
          final spec = _findSpecByPackage(pkg);
          final id = (map['id'] ?? spec?.id ?? pkg).toString();
          final name = (map['name'] ?? spec?.name ?? id).toString();
          final family = (map['family'] ?? spec?.family ?? 'chromium').toString();
          final executable = (map['executable'] ?? pkg).toString();
          final configDir = (map['configDir'] ?? '').toString();
          final isConfigured = map['isConfigured'] is bool ? map['isConfigured'] as bool : true;
          if (id.isNotEmpty) {
            detected.add(DetectedBrowser(
              id: id,
              name: name,
              family: family,
              executable: executable,
              configDir: configDir,
              isConfigured: isConfigured,
            ));
          }
        }
      }
      return detected;
    } catch (_) {
      return const [];
    }
  }

  static AndroidBrowserSpec? _findSpecByPackage(String packageName) {
    for (final spec in knownBrowserSpecs) {
      if (spec.packageName == packageName) return spec;
    }
    return null;
  }

  @override
  List<String> defaultChromiumConfigDirs({String? homeOverride}) => const [];

  @override
  List<String> firefoxConfigDirsFor(DetectedBrowser browser, {String? homeOverride}) => const [];

  @override
  List<String> allFirefoxConfigDirs({String? homeOverride}) => const [];

  @override
  List<Directory> discoverChromiumProfileDirs(String configDir) => const [];

  @override
  String? policyPathForBrowser(DetectedBrowser browser) => browser.policyPath;

  @override
  String? autostartFilePath({String? homeOverride}) => null;

  @override
  Future<bool> isAutostartEnabled({String? homeOverride}) async {
    try {
      final enabled = await _channel.invokeMethod<bool>('isAutostartEnabled');
      return enabled ?? false;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> enableAutostart({required String executablePath, String? homeOverride}) async {
    try {
      final ok = await _channel.invokeMethod<bool>('enableAutostart', {
        'executablePath': executablePath,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> disableAutostart({String? homeOverride}) async {
    try {
      final ok = await _channel.invokeMethod<bool>('disableAutostart');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  // --- Android UsageStats, Accessibility, Block Overlay & Permissions API (A1/A2) ---

  /// Returns the package name of the current foreground app (preferring
  /// `ChronosAccessibilityService` when active and falling back to `UsageStatsManager`).
  Future<String?> getForegroundApp() async {
    try {
      return await _channel.invokeMethod<String>('getForegroundApp');
    } catch (_) {
      return null;
    }
  }

  /// Streams foreground app package name updates from the native `EventChannel`.
  Stream<String?> watchForegroundApp() {
    return _eventChannel.receiveBroadcastStream().map((event) => event?.toString());
  }

  /// Returns the normalized host of the active browser tab when Accessibility
  /// is active and the foreground app is a supported browser.
  Future<String?> getForegroundSite() async {
    try {
      return await _channel.invokeMethod<String>('getForegroundSite');
    } catch (_) {
      return null;
    }
  }

  /// VISIBLE-COUNT: apps em janelas de app visíveis na tela que NÃO são a do foco (tela
  /// dividida, janela flutuante, PiP), com o host da aba quando for navegador. Vazio sem suporte.
  Future<List<({String packageName, String? host})>> getVisibleApps() async {
    try {
      final raw = await _channel.invokeMethod<List<dynamic>>('getVisibleApps');
      final out = <({String packageName, String? host})>[];
      for (final item in raw ?? const <dynamic>[]) {
        if (item is! Map) continue;
        final pkg = item['package']?.toString().trim() ?? '';
        if (pkg.isEmpty) continue;
        final host = item['host']?.toString().trim();
        out.add((packageName: pkg, host: (host == null || host.isEmpty) ? null : host));
      }
      return out;
    } catch (_) {
      return const [];
    }
  }

  /// Whether the screen is on and unlocked. Unknown counts as in use, so usage is never lost.
  Future<bool> isScreenInUse() async {
    try {
      return await _channel.invokeMethod<bool>('isScreenInUse') ?? true;
    } catch (_) {
      return true;
    }
  }

  /// Streams normalized active browser host updates from `chronos/platform/site_events`.
  Stream<String?> watchForegroundSite() {
    return _siteEventChannel
        .receiveBroadcastStream()
        .map((event) => event?.toString())
        .handleError((_) {});
  }

  /// Starts the local DNS-only `ChronosDnsVpnService` (requesting VPN consent if needed).
  Future<bool> startDnsVpn() async {
    try {
      final ok = await _channel.invokeMethod<bool>('startDnsVpn');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Stops the local DNS-only `ChronosDnsVpnService`.
  Future<bool> stopDnsVpn() async {
    try {
      final ok = await _channel.invokeMethod<bool>('stopDnsVpn');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Returns whether `ChronosDnsVpnService` is currently active.
  Future<bool> isDnsVpnRunning() async {
    try {
      final running = await _channel.invokeMethod<bool>('isDnsVpnRunning');
      return running ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Pushes the current list of blocked domains to `ChronosDnsVpnService`.
  Future<bool> setDnsBlockedDomains(List<String> domains) async {
    try {
      final ok = await _channel.invokeMethod<bool>('setDnsBlockedDomains', {
        'domains': domains,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Pushes the current list of allowed domain exceptions to `ChronosDnsVpnService`.
  Future<bool> setDnsAllowedDomains(List<String> domains) async {
    try {
      final ok = await _channel.invokeMethod<bool>('setDnsAllowedDomains', {
        'domains': domains,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Configures custom upstream DNS resolvers in `ChronosDnsVpnService` (e.g. family DNS).
  Future<bool> setDnsUpstreamServers(List<String> servers) async {
    try {
      final ok = await _channel.invokeMethod<bool>('setDnsUpstreamServers', {
        'servers': servers,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Configures the file path for the full adult domain blocklist in `ChronosDnsVpnService`.
  /// Passing `null` clears the file-backed adult list.
  @override
  Future<bool> setDnsAdultListPath(String? path) async {
    try {
      final ok = await _channel.invokeMethod<bool>('setDnsAdultListPath', {
        'path': path,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Returns today's foreground usage duration in milliseconds keyed by package name.
  Future<Map<String, int>> getDailyUsageByPackage() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('getDailyUsage');
      if (raw == null) return const {};
      final usage = <String, int>{};
      for (final entry in raw.entries) {
        final key = entry.key?.toString() ?? '';
        final val = entry.value;
        if (key.isNotEmpty && val is num) {
          usage[key] = val.toInt();
        }
      }
      return usage;
    } catch (_) {
      return const {};
    }
  }

  /// Returns the current state of Android permissions required by Chronos
  /// (`usageStats`, `notifications`, `overlay`, `batteryOptimizationIgnored`, `accessibility`).
  Future<Map<String, bool>> getPermissionsStatus() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('getPermissionsStatus');
      if (raw == null) return const {};
      final status = <String, bool>{};
      for (final entry in raw.entries) {
        final key = entry.key?.toString() ?? '';
        final val = entry.value;
        if (key.isNotEmpty && val is bool) {
          status[key] = val;
        }
      }
      return status;
    } catch (_) {
      return const {};
    }
  }

  /// Opens the system settings screen for the given [permission]
  /// (`usageStats`, `accessibility`, `overlay`, `notifications`, `batteryOptimization`).
  Future<bool> openPermissionScreen(String permission) async {
    try {
      final ok = await _channel.invokeMethod<bool>('openPermissionScreen', {
        'permission': permission,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Starts the persistent `ChronosForegroundService`.
  Future<bool> startForegroundService() async {
    try {
      final ok = await _channel.invokeMethod<bool>('startForegroundService');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Stops the `ChronosForegroundService`.
  Future<bool> stopForegroundService() async {
    try {
      final ok = await _channel.invokeMethod<bool>('stopForegroundService');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Displays the native `TYPE_ACCESSIBILITY_OVERLAY` block screen.
  /// For apps ([isSite] == false), returns the user to Home (`GLOBAL_ACTION_HOME`)
  /// when [goHome] is true; for sites ([isSite] == true), keeps the browser open
  /// and uses `GLOBAL_ACTION_BACK` on dismiss.
  Future<bool> showBlockScreen({
    required String groupName,
    required String reason,
    String timeUntilUnlock = '',
    String? badgeText,
    String? buttonText,
    String? packageName,
    bool goHome = true,
    bool isSite = false,
    String? actionServiceId,
    String? dismissButtonText,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('showBlockScreen', {
        'groupName': groupName,
        'reason': reason,
        'timeUntilUnlock': timeUntilUnlock,
        'badgeText': ?badgeText,
        'buttonText': ?buttonText,
        'packageName': ?packageName,
        'goHome': goHome,
        'isSite': isSite,
        'actionServiceId': ?actionServiceId,
        'dismissButtonText': ?dismissButtonText,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Syncs active FILTER-GUARD services and localized strings into Android native
  /// `AndroidProtectionStateStore` so `ChronosAccessibilityService` blocks native
  /// apps instantly even before Flutter ticks.
  Future<bool> syncFilterGuardState({
    required List<String> activeServices,
    String? badgeText,
    String? openButtonText,
    String? dismissButtonText,
    String? reasonTemplate,
    List<String>? connectedExtensionBrowsers,
    int? apiPort,
    List<String>? allowedPackages,
    String? unsupportedBrowserReason,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('syncFilterGuardState', {
        'activeServices': activeServices,
        'badgeText': ?badgeText,
        'openButtonText': ?openButtonText,
        'dismissButtonText': ?dismissButtonText,
        'reasonTemplate': ?reasonTemplate,
        'connectedExtensionBrowsers': ?connectedExtensionBrowsers,
        'apiPort': ?apiPort,
        'allowedPackages': ?allowedPackages,
        'unsupportedBrowserReason': ?unsupportedBrowserReason,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Returns whether [packageName] is an unsupported browser package.
  Future<bool> isUnknownBrowserPackage(String packageName) async {
    try {
      final ok = await _channel.invokeMethod<bool>('isUnknownBrowserPackage', {
        'packageName': packageName,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Consumes and clears the pending service ID when Android's native block overlay
  /// launched `MainActivity` to open the Focused Browser directly to a card.
  Future<String?> consumePendingFocusedBrowserService() async {
    try {
      final svc = await _channel.invokeMethod<String>('consumePendingFocusedBrowserService');
      return svc?.trim().isNotEmpty == true ? svc!.trim() : null;
    } catch (_) {
      return null;
    }
  }

  /// Consumes the action ("start" / "stop") the quick-settings tile left for the app to run.
  Future<String?> consumePendingTileAction() async {
    try {
      final a = await _channel.invokeMethod<String>('consumePendingTileAction');
      return a?.trim().isNotEmpty == true ? a!.trim() : null;
    } catch (_) {
      return null;
    }
  }

  /// Pushes the Pomodoro state to the quick-settings tile (works while the app is closed).
  Future<void> updatePomodoroTile({required String phase, required int remainingSeconds}) async {
    try {
      await _channel.invokeMethod<bool>('updatePomodoroTile', {
        'phase': phase,
        'remainingSeconds': remainingSeconds,
      });
    } catch (_) {}
  }

  /// BLOCK-PAGE: takes the browser's current tab to [url] (the local `/blocked` page)
  /// through the address bar. `false` = not possible (falls back to the block screen).
  Future<bool> navigateBrowserTo({required String packageName, required String url}) async {
    try {
      final ok = await _channel.invokeMethod<bool>('navigateBrowserTo', {
        'packageName': packageName,
        'url': url,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Hides the native `TYPE_ACCESSIBILITY_OVERLAY` block screen if visible.
  Future<bool> hideBlockScreen() async {
    try {
      final ok = await _channel.invokeMethod<bool>('hideBlockScreen');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Convenience check for whether `ChronosAccessibilityService` is enabled.
  Future<bool> isAccessibilityEnabled() async {
    final status = await getPermissionsStatus();
    return status['accessibility'] ?? false;
  }

  /// Convenience shortcut to open Android Accessibility settings.
  Future<bool> openAccessibilitySettings() => openPermissionScreen('accessibility');

  // --- Android A4a Anti-Burla, Device Admin, Local API Token & Trusted Clock ---

  /// Streams native anti-cheat system events (`tamper`, `time_changed`, `accessibility_changed`).
  Stream<Map<String, dynamic>> watchSystemEvents() {
    if (_useDefaultSystemEventChannel) {
      return _sharedSystemEventsStream ??= _systemEventChannel
          .receiveBroadcastStream()
          .where((event) => event is Map)
          .map((event) => Map<String, dynamic>.from(event as Map))
          .handleError((_) {});
    }
    return _systemEventChannel
        .receiveBroadcastStream()
        .where((event) => event is Map)
        .map((event) => Map<String, dynamic>.from(event as Map))
        .handleError((_) {});
  }

  /// Returns the persisted secret token for `127.0.0.1` API auth, creating it on first use.
  Future<String?> getOrCreateLocalApiToken() async {
    try {
      final token = await _channel.invokeMethod<String>('getOrCreateLocalApiToken');
      return token?.trim().isNotEmpty == true ? token!.trim() : null;
    } catch (_) {
      return null;
    }
  }

  /// Returns the persisted secret token if already generated.
  Future<String?> getLocalApiToken() async {
    try {
      final token = await _channel.invokeMethod<String>('getLocalApiToken');
      return token?.trim().isNotEmpty == true ? token!.trim() : null;
    } catch (_) {
      return null;
    }
  }

  /// Returns whether Chronos Device Admin is currently active.
  Future<bool> isDeviceAdminActive() async {
    try {
      final active = await _channel.invokeMethod<bool>('isDeviceAdminActive');
      return active ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Launches Android's Device Admin activation prompt for Chronos.
  Future<bool> requestDeviceAdmin() async {
    try {
      final ok = await _channel.invokeMethod<bool>('requestDeviceAdmin');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Deactivates Chronos Device Admin so the app can be uninstalled normally
  /// after Anti-Bypass is turned off (unless Device Owner is active).
  Future<bool> deactivateDeviceAdmin() async {
    try {
      final ok = await _channel.invokeMethod<bool>('deactivateDeviceAdmin');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Returns whether Chronos is currently set as Android Device Owner.
  Future<bool> isDeviceOwnerApp() async {
    try {
      final active = await _channel.invokeMethod<bool>('isDeviceOwnerApp');
      return active ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Applies or clears Device Owner parental policies (`setUninstallBlocked`,
  /// `DISALLOW_SAFE_BOOT`, `DISALLOW_FACTORY_RESET`, `DISALLOW_ADD_USER`).
  Future<bool> syncParentalDeviceOwnerPolicies(
    bool active, {
    bool guardianAuthorized = false,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('syncParentalDeviceOwnerPolicies', {
        'active': active,
        if (guardianAuthorized) 'guardianAuthorized': true,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Syncs whether parental mode is currently active in the engine to native protection state.
  Future<bool> setParentalModeActive(bool active) async {
    try {
      final ok = await _channel.invokeMethod<bool>('setParentalModeActive', {
        'active': active,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Syncs native Anti-Burla protection state and localized strings to `AndroidProtectionStateStore`.
  Future<bool> setAntiCheatProtectionState({
    required bool antiCheatActive,
    String? blockTitle,
    String? blockReason,
    String? blockBadge,
    String? blockButton,
    String? a11yNotifTitle,
    String? a11yNotifBody,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('setAntiCheatProtectionState', {
        'antiCheatActive': antiCheatActive,
        'blockTitle': ?blockTitle,
        'blockReason': ?blockReason,
        'blockBadge': ?blockBadge,
        'blockButton': ?blockButton,
        'a11yNotifTitle': ?a11yNotifTitle,
        'a11yNotifBody': ?a11yNotifBody,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Reads native Anti-Burla / parental protection state from `AndroidProtectionStateStore`
  /// outside the SQLite database (`"ab:0"`, `"parental"`, `"none"`, or `"unknown"` on failure).
  Future<String> getProtectionStateOutsideDb() async {
    try {
      final state = await _channel.invokeMethod<String>('getProtectionStateOutsideDb');
      final trimmed = state?.trim() ?? '';
      if (trimmed == 'none' ||
          trimmed == 'parental' ||
          trimmed == 'unknown' ||
          trimmed.startsWith('ab:')) {
        return trimmed;
      }
      return 'unknown';
    } catch (_) {
      return 'unknown';
    }
  }

  /// Shows a persistent ongoing notification warning that Accessibility was turned off.
  Future<bool> showAccessibilityDisabledNotification({
    String? title,
    String? body,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('showAccessibilityDisabledNotification', {
        'title': ?title,
        'body': ?body,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Cancels the persistent Accessibility-disabled notification.
  Future<bool> hideAccessibilityDisabledNotification() async {
    try {
      final ok = await _channel.invokeMethod<bool>('hideAccessibilityDisabledNotification');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> isAccessibilityReturnPenaltyPending() async {
    try {
      final pending = await _channel.invokeMethod<bool>('isAccessibilityReturnPenaltyPending');
      return pending ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> setAccessibilityReturnPenaltyPending(bool pending) async {
    try {
      final ok = await _channel.invokeMethod<bool>('setAccessibilityReturnPenaltyPending', {
        'pending': pending,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<List<Map<String, dynamic>>> consumePendingTamperEvents() async {
    try {
      final raw = await _channel.invokeMethod<List<dynamic>>('consumePendingTamperEvents');
      if (raw == null) return const [];
      return raw
          .whereType<Map>()
          .map((e) => Map<String, dynamic>.from(e))
          .toList();
    } catch (_) {
      return const [];
    }
  }

  Future<bool> consumePendingTimeChanged() async {
    try {
      final pending = await _channel.invokeMethod<bool>('consumePendingTimeChanged');
      return pending ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Reads Android `SystemClock.elapsedRealtime()`, wall-clock seconds, and boot count.
  Future<({int elapsedRealtimeMs, int wallNowSecs, int? bootCount, String? timeZoneId})?> getMonotonicClockInfo() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('getMonotonicClockInfo');
      if (raw == null) return null;
      final elapsed = raw['elapsedRealtimeMs'];
      final wall = raw['wallNowSecs'];
      if (elapsed is! num || wall is! num) return null;
      final bootRaw = raw['bootCount'];
      final bootCount = (bootRaw is num && bootRaw.toInt() >= 0) ? bootRaw.toInt() : null;
      final tzRaw = raw['timeZoneId']?.toString().trim();
      final timeZoneId = (tzRaw != null && tzRaw.isNotEmpty) ? tzRaw : null;
      return (
        elapsedRealtimeMs: elapsed.toInt(),
        wallNowSecs: wall.toInt(),
        bootCount: bootCount,
        timeZoneId: timeZoneId,
      );
    } catch (_) {
      return null;
    }
  }

  /// Copies text (such as the Firefox extension pairing token) to the Android clipboard.
  Future<bool> copyToClipboard(String text) async {
    if (text.isEmpty) return false;
    try {
      final ok = await _channel.invokeMethod<bool>('copyToClipboard', {'text': text});
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Returns launcher-visible Android applications with their package name and optional PNG icon.
  /// If [includeIcons] is false (default), the list returns immediately (< 1s) without blocking
  /// on icon decoding; icons are cached and can be loaded on demand via [getAppIcon].
  Future<List<AndroidInstalledApp>> getInstalledApps({bool includeIcons = false}) async {
    try {
      final raw = await _channel.invokeMethod<List<dynamic>>(
        'getInstalledApps',
        {'includeIcons': includeIcons},
      );
      if (raw == null) return const [];
      final out = <AndroidInstalledApp>[];
      for (final entry in raw) {
        if (entry is! Map) continue;
        final map = Map<dynamic, dynamic>.from(entry);
        final pkg = (map['packageName'] ?? '').toString().trim();
        if (pkg.isEmpty) continue;
        final rawName = (map['name'] ?? '').toString().trim();
        final name = rawName.isNotEmpty ? rawName : pkg;
        final rawIcon = map['icon'];
        Uint8List? iconBytes;
        if (rawIcon is Uint8List && rawIcon.isNotEmpty) {
          iconBytes = rawIcon;
        } else if (rawIcon is List) {
          final bytes = rawIcon.whereType<num>().map((e) => e.toInt()).toList();
          if (bytes.isNotEmpty) {
            iconBytes = Uint8List.fromList(bytes);
          }
        }
        out.add(AndroidInstalledApp(
          name: name,
          packageName: pkg,
          iconBytes: iconBytes,
        ));
      }
      return out;
    } on PlatformException catch (e) {
      throw AndroidPlatformException('getInstalledApps failed: ${e.message ?? e.code}');
    } catch (e) {
      if (e is AndroidPlatformException) rethrow;
      throw AndroidPlatformException('getInstalledApps failed: $e');
    }
  }

  /// Returns the raw PNG icon bytes for [packageName], or null if not found.
  Future<Uint8List?> getAppIcon(String packageName, {int sizePx = 48}) async {
    try {
      final raw = await _channel.invokeMethod<dynamic>('getAppIcon', {
        'packageName': packageName,
        'sizePx': sizePx,
      });
      if (raw == null) return null;
      if (raw is Uint8List) return raw;
      if (raw is List) {
        final bytes = raw.whereType<num>().map((e) => e.toInt()).toList();
        if (bytes.isNotEmpty) {
          return Uint8List.fromList(bytes);
        }
      }
      return null;
    } on PlatformException catch (e) {
      throw AndroidPlatformException('getAppIcon failed for $packageName: ${e.message ?? e.code}');
    } catch (e) {
      if (e is AndroidPlatformException) rethrow;
      throw AndroidPlatformException('getAppIcon failed for $packageName: $e');
    }
  }

  /// Returns whether Android whole-screen grayscale uses the native `daltonizer`
  /// filter or the semi-transparent Accessibility overlay approximation.
  Future<AndroidGrayscaleStatus?> getGrayscaleStatus() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('getGrayscaleStatus');
      if (raw == null) return null;
      return AndroidGrayscaleStatus(
        mode: (raw['mode'] ?? 'unavailable').toString(),
        isApproximation: raw['isApproximation'] == true,
        hasWriteSecureSettings: raw['hasWriteSecureSettings'] == true,
        isDeviceOwner: raw['isDeviceOwner'] == true,
        accessibilityActive: raw['accessibilityActive'] == true,
      );
    } catch (_) {
      return null;
    }
  }

  /// Applies Android whole-screen grayscale (`0.0..=1.0`), returning the active
  /// mode (`'daltonizer'`, `'overlay'`, `'off'`, or `'unavailable'`).
  Future<String> setSystemGrayscale(double intensity) async {
    try {
      final mode = await _channel.invokeMethod<String>('setSystemGrayscale', {
        'intensity': intensity.clamp(0.0, 1.0),
      });
      return mode ?? 'unavailable';
    } catch (_) {
      return 'unavailable';
    }
  }

  /// Clears any active Android system grayscale (`daltonizer` or Accessibility overlay).
  Future<bool> clearSystemGrayscale() async {
    try {
      final ok = await _channel.invokeMethod<bool>('clearSystemGrayscale');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Returns the writable Android external Documents directory for backups and CSV exports.
  Future<String?> getExportDirectory() async {
    try {
      final dir = await _channel.invokeMethod<String>('getExportDirectory');
      return dir?.trim().isNotEmpty == true ? dir!.trim() : null;
    } catch (_) {
      return null;
    }
  }

  /// Shares an exported file via Android Share Sheet and copies it to public Downloads.
  /// Returns the destination path (e.g. `Download/Chronos/filename.csv`) or null if failed.
  Future<String?> shareOrSaveExport({
    required String filePath,
    required String mimeType,
    String? title,
  }) async {
    final cleanPath = filePath.trim();
    if (cleanPath.isEmpty) return null;
    try {
      final res = await _channel.invokeMethod<String>('shareOrSaveExport', {
        'path': cleanPath,
        'mimeType': mimeType,
        'title': title ?? 'Chronos',
      });
      return res?.trim().isNotEmpty == true ? res!.trim() : null;
    } catch (_) {
      return null;
    }
  }

  /// Resolves the human-readable application label for [packageName] from PackageManager.
  Future<String?> getAppLabel(String packageName) async {
    final pkg = packageName.trim();
    if (pkg.isEmpty) return null;
    try {
      final label = await _channel.invokeMethod<String>('getAppLabel', {
        'packageName': pkg,
      });
      return label?.trim().isNotEmpty == true ? label!.trim() : null;
    } catch (_) {
      return null;
    }
  }

  /// Syncs localized texts for the persistent `ChronosForegroundService` notification.
  Future<bool> syncForegroundNotificationTexts({
    required String title,
    required String body,
    required String channelDescription,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('syncForegroundNotificationTexts', {
        'title': title,
        'body': body,
        'channelDescription': channelDescription,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Opens the Android system file picker (`ACTION_OPEN_DOCUMENT`) for a backup `.json` file
  /// and copies the selection to a readable temporary file path.
  Future<String?> pickBackupFile() async {
    try {
      final path = await _channel.invokeMethod<String>('pickBackupFile');
      return path?.trim().isNotEmpty == true ? path!.trim() : null;
    } catch (_) {
      return null;
    }
  }

  // --- Android Floating Pill Overlay (A-3) ---

  /// Syncs pill display preferences and theme/style tokens to the native Android pill overlay.
  Future<bool> syncPillConfig({
    required bool enabled,
    required double alpha,
    required double scale,
    required bool hideToEye,
    bool? hideWhenAppOpen,
    required String uiStyle,
    required String themeMode,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('syncPillConfig', {
        'enabled': enabled,
        'alpha': alpha.clamp(0.15, 1.0),
        'scale': scale.clamp(0.70, 1.60),
        'hideToEye': hideToEye,
        'hideWhenAppOpen': ?hideWhenAppOpen,
        'uiStyle': uiStyle,
        'themeMode': themeMode,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Updates the active foreground rule state shown in the native Android pill overlay.
  Future<bool> updatePillState({
    required bool active,
    String? activityKey,
    String? entityId,
    String? displayName,
    String? iconName,
    String? targetType,
    int remainingSeconds = 0,
    int dailyQuotaSeconds = 0,
    bool isBlocked = false,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('updatePillState', {
        'active': active,
        'activityKey': ?activityKey,
        'entityId': ?entityId,
        'displayName': ?displayName,
        'iconName': ?iconName,
        'targetType': ?targetType,
        'remainingSeconds': remainingSeconds,
        'dailyQuotaSeconds': dailyQuotaSeconds,
        'isBlocked': isBlocked,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Displays a 3-second Q1 quota threshold notice inside the native Android pill overlay.
  Future<bool> showPillQuotaNotice({
    required String displayName,
    required String kind,
    required int value,
    required String level,
    int seq = 0,
  }) async {
    try {
      final ok = await _channel.invokeMethod<bool>('showPillQuotaNotice', {
        'displayName': displayName,
        'kind': kind,
        'value': value,
        'level': level,
        'seq': seq,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Hides the native Android pill overlay.
  Future<bool> hidePillOverlay() async {
    try {
      final ok = await _channel.invokeMethod<bool>('hidePillOverlay');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Reads whether the native Android pill hides while `MainActivity` is open in foreground.
  Future<bool> getPillHideWhenAppOpen() async {
    try {
      final hide = await _channel.invokeMethod<bool>('getPillHideWhenAppOpen');
      return hide ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Sets whether the native Android pill hides while `MainActivity` is open in foreground.
  Future<bool> setPillHideWhenAppOpen(bool enabled) async {
    try {
      final ok = await _channel.invokeMethod<bool>('setPillHideWhenAppOpen', {
        'enabled': enabled,
      });
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Resets the dragged native Android pill position back to the bottom-right corner.
  Future<bool> resetPillPosition() async {
    try {
      final ok = await _channel.invokeMethod<bool>('resetPillPosition');
      return ok ?? false;
    } catch (_) {
      return false;
    }
  }

  /// Returns a human-readable device name on Android (avoiding `"localhost"`).
  Future<String?> getDeviceName() async {
    try {
      final name = await _channel.invokeMethod<String>('getDeviceName');
      final trimmed = name?.trim();
      if (trimmed == null || trimmed.isEmpty) return null;
      return trimmed;
    } catch (_) {
      return null;
    }
  }
}
