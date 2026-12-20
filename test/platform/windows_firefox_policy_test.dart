import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

class _MockWindowsPolicyServices extends WindowsPlatformServices {
  final List<DetectedBrowser> installedBrowsers;
  final List<Map<String, dynamic>> sentRequests = [];
  bool failStore = false;
  bool failFirefox = false;

  _MockWindowsPolicyServices({required this.installedBrowsers})
      : super(
          pipeSender: (pipe, line) async => jsonEncode({'ok': true, 'message': 'ok'}),
          envOverride: const {
            'ProgramFiles': r'C:\Program Files',
            'ProgramFiles(x86)': r'C:\Program Files (x86)',
            'LOCALAPPDATA': r'C:\Users\Alice\AppData\Local',
            'APPDATA': r'C:\Users\Alice\AppData\Roaming',
          },
        );

  @override
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  }) async =>
      installedBrowsers;

  @override
  Future<({bool success, String message})> applyStoreExtensions({
    bool chrome = true,
    bool edge = true,
    bool remove = false,
  }) async {
    sentRequests.add({
      'cmd': 'apply_store_extensions',
      'chrome': chrome,
      'edge': edge,
      'remove': remove,
    });
    return (
      success: !failStore,
      message: failStore ? 'store failed' : 'store applied',
    );
  }

  @override
  Future<({bool success, String message})> applyFirefoxPolicy({
    List<String> installDirs = const [],
    String? xpiPath,
    bool blockPrivateBrowsing = true,
    String? dohProviderUrl,
    String? caCertPath,
    String? pacFileUrl,
    bool remove = false,
  }) async {
    sentRequests.add({
      'cmd': 'apply_firefox_policy',
      'install_dirs': installDirs,
      'xpi_path': xpiPath,
      'block_private_browsing': blockPrivateBrowsing,
      'remove': remove,
    });
    return (
      success: !failFirefox,
      message: failFirefox ? 'firefox failed' : 'firefox applied',
    );
  }
}

DetectedBrowser _firefoxBrowser() => DetectedBrowser(
      id: 'firefox',
      name: 'Firefox',
      family: 'firefox',
      executable: r'C:\Program Files\Mozilla Firefox\firefox.exe',
      configDir: r'C:\Users\Alice\AppData\Roaming\Mozilla\Firefox',
    );

DetectedBrowser _chromeBrowser() => DetectedBrowser(
      id: 'chrome',
      name: 'Google Chrome',
      family: 'chromium',
      executable: r'C:\Program Files\Google\Chrome\Application\chrome.exe',
      configDir: r'C:\Users\Alice\AppData\Local\Google\Chrome\User Data',
    );

Widget _wrap(Widget child) {
  final style = chronosStyleCatalog.first;
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    theme: style.toThemeData(Brightness.dark),
    home: Scaffold(body: child),
  );
}

void main() {
  late Directory tmpDir;
  late Directory guardDir;
  late Directory appDir;

  setUp(() {
    setAppLanguageCode('pt-BR');
    tmpDir = Directory.systemTemp.createTempSync('chronos_fx_win_policy_');
    guardDir = Directory('${tmpDir.path}/ProgramData/Chronos')..createSync(recursive: true);
    appDir = Directory('${tmpDir.path}/App')..createSync(recursive: true);
    ChronosGuardService.isWindowsOverride = true;
    ChronosGuardService.lastPolicyError = null;
    ChronosProfile.isDevOverride = false;
  });

  tearDown(() {
    ChronosGuardService.isWindowsOverride = null;
    ChronosGuardService.windowsServicesOverride = null;
    ChronosGuardService.lastPolicyError = null;
    ChronosProfile.isDevOverride = null;
    try {
      tmpDir.deleteSync(recursive: true);
    } catch (_) {}
  });

  group('Windows Firefox signed XPI resolution & policy application', () {
    test('uses XPI in guard folder (and prefers guard folder over app folder)', () async {
      final guardXpi = File('${guardDir.path}/chronos-signed.xpi')
        ..writeAsBytesSync([1, 2, 3]);
      final appXpi = File(
        '${appDir.path}/data/chronos_assets/chronos_extension_firefox/signed.xpi',
      )
        ..createSync(recursive: true)
        ..writeAsBytesSync([4, 5, 6]);
      expect(appXpi.existsSync(), isTrue);

      final win = _MockWindowsPolicyServices(installedBrowsers: [_firefoxBrowser()]);
      final res = await ChronosGuardService.applyPoliciesIfInstalledWithResult(
        windowsServices: win,
        guardDataDirOverride: guardDir.path,
        appDirOverride: appDir.path,
        isDevOverride: false,
      );

      expect(res.success, isTrue);
      final ffCall = win.sentRequests.singleWhere((r) => r['cmd'] == 'apply_firefox_policy');
      expect(ffCall['xpi_path'], guardXpi.path);
    });

    test('falls back to XPI in app folder when guard folder has none (chronos_assets & flutter_assets)', () async {
      final appAssetsXpi = File(
        '${appDir.path}/data/chronos_assets/chronos_extension_firefox/signed.xpi',
      )
        ..createSync(recursive: true)
        ..writeAsBytesSync([1, 2, 3]);

      final win = _MockWindowsPolicyServices(installedBrowsers: [_firefoxBrowser()]);
      final ok = await ChronosGuardService.applyPoliciesIfInstalled(
        windowsServices: win,
        guardDataDirOverride: guardDir.path,
        appDirOverride: appDir.path,
        isDevOverride: false,
      );

      expect(ok, isTrue);
      final ffCall = win.sentRequests.singleWhere((r) => r['cmd'] == 'apply_firefox_policy');
      expect(ffCall['xpi_path'], appAssetsXpi.path);

      // Also supports data/flutter_assets/.../signed.xpi when chronos_assets is absent
      appAssetsXpi.deleteSync();
      final flutterAssetsXpi = File(
        '${appDir.path}/data/flutter_assets/chronos_extension_firefox/signed.xpi',
      )
        ..createSync(recursive: true)
        ..writeAsBytesSync([7, 8, 9]);

      final win2 = _MockWindowsPolicyServices(installedBrowsers: [_firefoxBrowser()]);
      final ok2 = await ChronosGuardService.applyPoliciesIfInstalled(
        windowsServices: win2,
        guardDataDirOverride: guardDir.path,
        appDirOverride: appDir.path,
        isDevOverride: false,
      );

      expect(ok2, isTrue);
      final ffCall2 = win2.sentRequests.singleWhere((r) => r['cmd'] == 'apply_firefox_policy');
      expect(ffCall2['xpi_path'], flutterAssetsXpi.path);
    });

    test('returns false with "extensão assinada ausente" when Firefox is installed and no XPI exists', () async {
      final win = _MockWindowsPolicyServices(installedBrowsers: [_firefoxBrowser()]);

      final ok = await ChronosGuardService.applyPoliciesIfInstalled(
        windowsServices: win,
        guardDataDirOverride: guardDir.path,
        appDirOverride: appDir.path,
        isDevOverride: false,
      );

      expect(ok, isFalse);
      expect(ChronosGuardService.lastPolicyError, contains('extensão assinada ausente'));
      expect(
        win.sentRequests.where((r) => r['cmd'] == 'apply_firefox_policy'),
        isEmpty,
      );
    });

    test('does not require XPI when Firefox is not installed and succeeds for store policies', () async {
      final win = _MockWindowsPolicyServices(installedBrowsers: [_chromeBrowser()]);

      final res = await ChronosGuardService.applyPoliciesIfInstalledWithResult(
        windowsServices: win,
        guardDataDirOverride: guardDir.path,
        appDirOverride: appDir.path,
        isDevOverride: false,
      );

      expect(res.success, isTrue);
      expect(win.sentRequests.map((r) => r['cmd']), ['apply_store_extensions']);
      // W-STORE-FORCELIST (18/12): sem loja no W — só APAGA a política de loja antiga, nunca grava.
      expect(win.sentRequests.single['remove'], isTrue);
    });

    test('W-STORE-FORCELIST: nenhum caminho de instalação grava a política de loja (remove sempre)', () async {
      final win = _MockWindowsPolicyServices(installedBrowsers: [_chromeBrowser()]);
      await ChronosGuardService.applyPoliciesIfInstalledWithResult(
        windowsServices: win,
        guardDataDirOverride: guardDir.path,
        appDirOverride: appDir.path,
        isDevOverride: false,
      );
      final store = win.sentRequests.where((r) => r['cmd'] == 'apply_store_extensions').toList();
      expect(store, isNotEmpty);
      expect(store.every((r) => r['remove'] == true), isTrue, reason: '$store');
    });

    test('dev build gate: skips without env, applies with CHRONOS_DEV_APPLY_POLICIES=1, skips other values', () async {
      final guardXpi = File('${guardDir.path}/chronos-signed.xpi')
        ..writeAsBytesSync([1, 2, 3]);

      // 1. Dev without env var -> does not apply
      final winNoEnv = _MockWindowsPolicyServices(installedBrowsers: [_firefoxBrowser()]);
      final okNoEnv = await ChronosGuardService.applyPoliciesIfInstalled(
        windowsServices: winNoEnv,
        guardDataDirOverride: guardDir.path,
        appDirOverride: appDir.path,
        isDevOverride: true,
        envOverride: const {},
      );
      expect(okNoEnv, isFalse);
      expect(winNoEnv.sentRequests, isEmpty);

      // 2. Dev with CHRONOS_DEV_APPLY_POLICIES=1 -> applies
      final winEnabled = _MockWindowsPolicyServices(installedBrowsers: [_firefoxBrowser()]);
      final okEnabled = await ChronosGuardService.applyPoliciesIfInstalled(
        windowsServices: winEnabled,
        guardDataDirOverride: guardDir.path,
        appDirOverride: appDir.path,
        isDevOverride: true,
        envOverride: const {'CHRONOS_DEV_APPLY_POLICIES': '1'},
      );
      expect(okEnabled, isTrue);
      expect(
        winEnabled.sentRequests.map((r) => r['cmd']),
        containsAll(['apply_store_extensions', 'apply_firefox_policy']),
      );
      final ffCall = winEnabled.sentRequests.singleWhere((r) => r['cmd'] == 'apply_firefox_policy');
      expect(ffCall['xpi_path'], guardXpi.path);

      // 3. Dev with CHRONOS_DEV_APPLY_POLICIES != "1" -> does not apply
      for (final val in ['0', 'true', 'yes', '2', '']) {
        final winOther = _MockWindowsPolicyServices(installedBrowsers: [_firefoxBrowser()]);
        final okOther = await ChronosGuardService.applyPoliciesIfInstalled(
          windowsServices: winOther,
          guardDataDirOverride: guardDir.path,
          appDirOverride: appDir.path,
          isDevOverride: true,
          envOverride: {'CHRONOS_DEV_APPLY_POLICIES': val},
        );
        expect(okOther, isFalse, reason: 'value "$val" must not apply policies in dev');
        expect(winOther.sentRequests, isEmpty, reason: 'value "$val" must not touch pipe');
      }
    });

    testWidgets('browser protection screen shows "Firefox: extensão assinada ausente" when XPI is missing', (tester) async {
      final guardStatus = const ChronosGuardStatus(
        isInstalled: true,
        isRunning: true,
        isChromeProtected: true,
        isChromiumProtected: false,
        isFirefoxProtected: false,
        isEdgeProtected: true,
      );

      final st = BrowserExtensionInstaller.describeBrowserStatus(
        _firefoxBrowser(),
        homeOverride: tmpDir.path,
        policyPathOverride: '${tmpDir.path}/nonexistent/policies.json',
        isWindowsOverride: true,
        guardStatus: guardStatus,
        hasSignedFirefoxXpiOverride: false,
      );
      expect(st.installed, isFalse);
      expect(st.statusLabel, tr.winFirefoxExtensaoAssinadaAusente);
      expect(tr.winFirefoxExtensaoAssinadaAusente, 'Firefox: extensão assinada ausente');

      await tester.pumpWidget(
        _wrap(
          BrowserStatusChipsWrap(
            browsers: [_firefoxBrowser()],
            guardStatus: guardStatus,
            isWindowsOverride: true,
            hasSignedFirefoxXpiOverride: false,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.textContaining('Firefox: extensão assinada ausente'), findsOneWidget);

      // Re-applying via ManualBrowserFallbackTile surfaces the clear missing-XPI message
      final win = _MockWindowsPolicyServices(installedBrowsers: [_firefoxBrowser()]);
      ChronosGuardService.windowsServicesOverride = win;
      String? feedbackMsg;
      bool? feedbackOk;
      await tester.pumpWidget(
        _wrap(
          ManualBrowserFallbackTile(
            browsers: [_firefoxBrowser()],
            guardStatus: guardStatus,
            isWindowsOverride: true,
            onFeedback: (msg, ok) {
              feedbackMsg = msg;
              feedbackOk = ok;
            },
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.instalacaoManualFallbackAvancado));
      await tester.pumpAndSettle();
      await tester.tap(find.text(tr.winReaplicarPoliticasServico));
      await tester.pumpAndSettle();

      expect(feedbackOk, isFalse);
      expect(feedbackMsg, 'Firefox: extensão assinada ausente');
    });

    test('CI release workflow shares Linux signed.xpi with Windows job and fails if secrets existed without XPI', () {
      final workflow = File('.github/workflows/release.yml').readAsStringSync();
      final iss = File('windows/installer/chronos.iss').readAsStringSync();

      // Linux job exposes has_signed_xpi output and uploads signed.xpi artifact
      expect(workflow, contains('has_signed_xpi'));
      expect(workflow, contains('upload-artifact@v4'));
      expect(workflow, contains('chronos_extension_firefox/signed.xpi'));

      // Windows job depends on Linux job and downloads the signed XPI artifact
      expect(workflow, contains('needs: linux-x64'));
      expect(workflow, contains('download-artifact@v4'));
      expect(workflow, contains('needs.linux-x64.outputs.has_signed_xpi'));

      // Windows job verifies XPI presence before/during installer build when secrets were present
      expect(workflow, contains('/DRequireSignedXpi=1'));
      expect(workflow, contains('build/windows/x64/runner/Release/data/chronos_assets/chronos_extension_firefox/signed.xpi'));

      // Inno Setup enforces signed.xpi when RequireSignedXpi is defined and stages it to {commonappdata}\Chronos\chronos-signed.xpi
      expect(iss, contains('#ifdef RequireSignedXpi'));
      expect(iss, contains(r'DestDir: "{commonappdata}\Chronos"; DestName: "chronos-signed.xpi"'));
    });
  });
}
