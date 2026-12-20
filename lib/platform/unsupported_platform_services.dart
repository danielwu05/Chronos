import 'dart:async';
import 'dart:io';

import 'platform_services.dart';

/// Stub [PlatformServices] for platforms not yet implemented (Windows, Android).
class UnsupportedPlatformServices extends PlatformServices {
  @override
  final String name;

  UnsupportedPlatformServices(this.name);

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
  }) async =>
      false;

  @override
  Future<bool> isDoNotDisturbOn() async => false;

  @override
  Future<bool> openUrl(String url) async => false;

  @override
  Future<bool> openFile(String path) async => false;

  @override
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  }) async =>
      const [];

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
  Future<bool> isAutostartEnabled({String? homeOverride}) async => false;

  @override
  Future<bool> enableAutostart({required String executablePath, String? homeOverride}) async => false;

  @override
  Future<bool> disableAutostart({String? homeOverride}) async => false;

  @override
  Future<bool> setDnsAdultListPath(String? path) async => false;
}
