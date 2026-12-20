import 'dart:convert';

import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _FakePrivacyRustApi extends FakeRustLibApi {
  bool priv = true;
  bool guest = true;

  @override
  bool crateApiAdultGetPrivateBrowsingBlock() => priv;

  @override
  bool crateApiAdultGetGuestModeBlock() => guest;
}

class _FakeWindowsBrowsers extends WindowsPlatformServices {
  final List<DetectedBrowser> browsers;

  _FakeWindowsBrowsers({
    required this.browsers,
  });

  @override
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  }) async =>
      browsers;
}

void main() {
  final fakeApi = _FakePrivacyRustApi();

  setUpAll(() {
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    fakeApi.priv = true;
    fakeApi.guest = true;
    ChronosGuardService.isWindowsOverride = true;
    ChronosProfile.isDevOverride = false;
  });

  tearDown(() {
    ChronosGuardService.isWindowsOverride = null;
    ChronosGuardService.windowsServicesOverride = null;
    ChronosProfile.isDevOverride = null;
  });

  test('PRIVATE-W: applyPrivateBrowsingBlock and applyGuestModeBlock send pipe commands and surface refusal', () async {
    final sent = <Map<String, dynamic>>[];
    var refuseUnlock = false;
    final win = WindowsPlatformServices(
      pipeSender: (pipe, line) async {
        expect(pipe, WindowsPlatformServices.guardPipeName);
        final decoded = jsonDecode(line.trim()) as Map<String, dynamic>;
        sent.add(decoded);
        if (refuseUnlock && decoded['blocked'] == false) {
          return jsonEncode({'ok': false, 'message': 'Anti-Burla ativo'});
        }
        return jsonEncode({'ok': true, 'message': 'ok'});
      },
    );
    ChronosGuardService.windowsServicesOverride = win;

    expect(
      await ChronosGuardService.applyPrivateBrowsingBlock(true, windowsServices: win),
      isNull,
    );
    expect(await ChronosGuardService.applyGuestModeBlock(true), isNull);

    refuseUnlock = true;
    expect(
      await ChronosGuardService.applyPrivateBrowsingBlock(false, windowsServices: win),
      'Anti-Burla ativo',
    );
    expect(await ChronosGuardService.applyGuestModeBlock(false), 'Anti-Burla ativo');

    refuseUnlock = false;
    expect(
      await ChronosGuardService.applyPrivateBrowsingBlock(false, windowsServices: win),
      isNull,
    );
    expect(await ChronosGuardService.applyGuestModeBlock(false), isNull);

    expect(sent, [
      {'cmd': 'set_incognito', 'blocked': true},
      {'cmd': 'set_guest', 'blocked': true},
      {'cmd': 'set_incognito', 'blocked': false},
      {'cmd': 'set_guest', 'blocked': false},
      {'cmd': 'set_incognito', 'blocked': false},
      {'cmd': 'set_guest', 'blocked': false},
    ]);
  });

  test('PRIVATE-W: syncWindowsPrivacyPolicies syncs current DB flags on startup and respects dev gate', () async {
    final sent = <Map<String, dynamic>>[];
    final win = WindowsPlatformServices(
      pipeSender: (pipe, line) async {
        sent.add(jsonDecode(line.trim()) as Map<String, dynamic>);
        return jsonEncode({'ok': true, 'message': 'ok'});
      },
    );

    // Dev without CHRONOS_DEV_APPLY_POLICIES=1 skips pipe.
    final devSkip = await ChronosGuardService.syncWindowsPrivacyPolicies(
      windowsServices: win,
      isDevOverride: true,
      envOverride: const {},
    );
    expect(devSkip.success, isFalse);
    expect(sent, isEmpty);

    // Syncs priv=false, guest=true from DB.
    fakeApi.priv = false;
    fakeApi.guest = true;
    final res = await ChronosGuardService.syncWindowsPrivacyPolicies(
      windowsServices: win,
      isDevOverride: false,
    );
    expect(res.success, isTrue);
    expect(sent, [
      {'cmd': 'set_incognito', 'blocked': false},
      {'cmd': 'set_guest', 'blocked': true},
    ]);
  });

  test('PRIVATE-W: openIncognitoPermissionPages opens Chromium extension pages on Windows and honors skip', () async {
    final launched = <(String, String)>[];
    final win = _FakeWindowsBrowsers(
      browsers: [
        DetectedBrowser(
          id: 'edge',
          name: 'Microsoft Edge',
          family: 'chromium',
          executable: r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe',
          configDir: r'C:\Users\Alice\AppData\Local\Microsoft\Edge\User Data',
        ),
        DetectedBrowser(
          id: 'chrome',
          name: 'Google Chrome',
          family: 'chromium',
          executable: r'C:\Program Files\Google\Chrome\Application\chrome.exe',
          configDir: r'C:\Users\Alice\AppData\Local\Google\Chrome\User Data',
        ),
        DetectedBrowser(
          id: 'brave',
          name: 'Brave',
          family: 'chromium',
          executable: r'C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe',
          configDir: r'C:\Users\Alice\AppData\Local\BraveSoftware\Brave-Browser\User Data',
        ),
        DetectedBrowser(
          id: 'firefox',
          name: 'Firefox',
          family: 'firefox',
          executable: r'C:\Program Files\Mozilla Firefox\firefox.exe',
          configDir: r'C:\Users\Alice\AppData\Roaming\Mozilla\Firefox',
        ),
      ],
    );

    final opened = await BrowserExtensionInstaller.openIncognitoPermissionPages(
      skip: const {'chrome'},
      windowsServices: win,
      processStarterOverride: (exe, args) async {
        launched.add((exe, args.single));
      },
    );

    expect(opened, ['Microsoft Edge', 'Brave']);
    expect(launched, [
      (
        r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe',
        'edge://extensions/?id=${BrowserExtensionInstaller.extensionId}',
      ),
      (
        r'C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe',
        'brave://extensions/?id=${BrowserExtensionInstaller.extensionId}',
      ),
    ]);
  });
}
