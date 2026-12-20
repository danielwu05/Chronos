import 'dart:async';
import 'dart:io';

import 'android_platform_services.dart';
import 'linux_platform_services.dart';
import 'unsupported_platform_services.dart';
import 'windows_platform_services.dart';

class DetectedBrowser {
  final String id;
  final String name;
  final String family; // 'chromium' or 'firefox'
  final String executable;
  final String configDir;
  final bool isConfigured;
  final bool isFlatpak;
  final String? flatpakAppId;
  final String? policyPath;

  DetectedBrowser({
    required this.id,
    required this.name,
    required this.family,
    required this.executable,
    required this.configDir,
    this.isConfigured = true,
    this.isFlatpak = false,
    this.flatpakAppId,
    this.policyPath,
  });
}

/// Platform abstraction layer for OS-specific desktop services in Dart:
/// notifications, opening URLs/files, browser profile discovery, and autostart.
abstract class PlatformServices {
  static PlatformServices? _override;
  static final PlatformServices _defaultInstance = _createDefault();

  static PlatformServices get current => _override ?? _defaultInstance;

  static void setTestOverride(PlatformServices? services) {
    _override = services;
  }

  static PlatformServices _createDefault() {
    if (Platform.isLinux) return LinuxPlatformServices();
    if (Platform.isWindows) return WindowsPlatformServices();
    if (Platform.isAndroid) return AndroidPlatformServices();
    return UnsupportedPlatformServices(Platform.operatingSystem);
  }

  String get name;

  // Notifications
  Future<bool> sendNotification({
    required String title,
    required String body,
    String urgency = 'normal',
    int expireTimeMs = 5000,
    String appName = 'Chronos Focus',
    String? tag,
    String? actionLabel,
    FutureOr<void> Function()? onAction,
  });

  Future<bool> isDoNotDisturbOn();

  // Open URL / file
  Future<bool> openUrl(String url);
  Future<bool> openFile(String path);

  // Browser paths & profile discovery
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  });

  List<String> defaultChromiumConfigDirs({String? homeOverride});
  List<String> firefoxConfigDirsFor(DetectedBrowser browser, {String? homeOverride});
  List<String> allFirefoxConfigDirs({String? homeOverride});
  List<Directory> discoverChromiumProfileDirs(String configDir);
  String? policyPathForBrowser(DetectedBrowser browser);

  // Autostart
  String? autostartFilePath({String? homeOverride});
  Future<bool> isAutostartEnabled({String? homeOverride});
  Future<bool> enableAutostart({required String executablePath, String? homeOverride});
  Future<bool> disableAutostart({String? homeOverride});

  // Adult DNS blocklist path (Android DNS VPN; no-op elsewhere)
  Future<bool> setDnsAdultListPath(String? path);
}
