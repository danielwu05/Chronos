import 'dart:async';
import 'dart:io';

import 'package:chronos_app/main.dart' show ChronosGuideHost;
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/browser_extension_guard.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

class _FakeWinServices extends WindowsPlatformServices {
  final List<DetectedBrowser> browsers;

  _FakeWinServices(this.browsers);

  @override
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  }) async =>
      browsers;
}

List<DetectedBrowser> _sampleWinBrowsers() => [
      DetectedBrowser(
        id: 'chrome',
        name: 'Google Chrome',
        family: 'chromium',
        executable: r'C:\Program Files\Google\Chrome\Application\chrome.exe',
        configDir: r'C:\Users\dev\AppData\Local\Google\Chrome\User Data',
      ),
      DetectedBrowser(
        id: 'edge',
        name: 'Microsoft Edge',
        family: 'chromium',
        executable: r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe',
        configDir: r'C:\Users\dev\AppData\Local\Microsoft\Edge\User Data',
      ),
    ];

void main() {
  setUp(() {
    BrowserExtensionGuard.resetForTest();
    BrowserExtensionInstaller.showGuideDialogHandler = null;
  });

  tearDown(() {
    BrowserExtensionGuard.resetForTest();
    BrowserExtensionInstaller.showGuideDialogHandler = null;
  });

  group('W-EXT-UNPACKED mini 2: guide grace period (unit)', () {
    test('1. guide_grace_open_allows_browser_without_extension', () {
      final t0 = DateTime(2026, 12, 19, 12, 0, 0);
      final now = t0.add(const Duration(minutes: 3));

      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          browserOpenedAt: t0,
          lastInstallAt: null,
          isGuideOpen: true,
          guideOpenedAt: t0,
        ),
        isFalse,
      );

      expect(
        shouldCloseBrowserForPendingBreath(
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          lastInstallAt: null,
          isForegroundWindow: true,
          hasPendingBreathSite: true,
          isGuideOpen: true,
          guideOpenedAt: t0,
        ),
        isFalse,
      );
    });

    test('2. guide_grace_closed_closes_browser_without_extension', () {
      final t0 = DateTime(2026, 12, 19, 12, 0, 0);
      final now = t0.add(const Duration(minutes: 3));

      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          browserOpenedAt: t0,
          lastInstallAt: null,
          isGuideOpen: false,
          guideOpenedAt: t0,
        ),
        isTrue,
      );
    });

    test('3. guide_grace_expires_after_10_minutes', () {
      final t0 = DateTime(2026, 12, 19, 12, 0, 0);

      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'chrome',
          now: t0.add(const Duration(minutes: 10)),
          lastReportAt: null,
          browserOpenedAt: t0,
          lastInstallAt: null,
          isGuideOpen: true,
          guideOpenedAt: t0,
        ),
        isFalse,
      );

      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'chrome',
          now: t0.add(const Duration(minutes: 10, seconds: 1)),
          lastReportAt: null,
          browserOpenedAt: t0,
          lastInstallAt: null,
          isGuideOpen: true,
          guideOpenedAt: t0,
        ),
        isTrue,
      );
    });

    test('4. guide_grace_reopen_does_not_renew_within_10_min', () {
      final t0 = DateTime(2026, 12, 19, 12, 0, 0);

      BrowserExtensionGuard.markGuideOpened(t0);
      expect(BrowserExtensionGuard.isGuideOpen, isTrue);
      expect(BrowserExtensionGuard.guideOpenedAt, t0);

      BrowserExtensionGuard.markGuideClosed();
      expect(BrowserExtensionGuard.isGuideOpen, isFalse);

      // Reopening at t0 + 6 min must NOT reset guideOpenedAt to t0 + 6 min.
      BrowserExtensionGuard.markGuideOpened(t0.add(const Duration(minutes: 6)));
      expect(BrowserExtensionGuard.isGuideOpen, isTrue);
      expect(BrowserExtensionGuard.guideOpenedAt, t0);

      // At t0 + 10m01s, grace from original t0 has expired.
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: t0.add(const Duration(minutes: 10, seconds: 1)),
          lastReportAt: null,
          browserOpenedAt: t0,
          lastInstallAt: null,
          isGuideOpen: BrowserExtensionGuard.isGuideOpen,
          guideOpenedAt: BrowserExtensionGuard.guideOpenedAt,
        ),
        isTrue,
      );

      // After closing and reopening past the 10 min window, a new window starts.
      BrowserExtensionGuard.markGuideClosed();
      final t11 = t0.add(const Duration(minutes: 11));
      BrowserExtensionGuard.markGuideOpened(t11);
      expect(BrowserExtensionGuard.guideOpenedAt, t11);
    });

    test('5. guide_grace_clock_stepped_backwards_does_not_grant_grace', () {
      final t0 = DateTime(2026, 12, 19, 12, 0, 0);
      final rolledBack = t0.subtract(const Duration(minutes: 5));

      expect(
        isWithinGuideOpenGracePeriod(
          now: rolledBack,
          isGuideOpen: true,
          guideOpenedAt: t0,
        ),
        isFalse,
      );

      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: rolledBack,
          lastReportAt: null,
          browserOpenedAt: t0.subtract(const Duration(minutes: 10)),
          lastInstallAt: null,
          isGuideOpen: true,
          guideOpenedAt: t0,
        ),
        isTrue,
      );
    });

    test('6. guide_guard_checkNow_respects_guide_open_and_close', () async {
      final t0 = DateTime(2026, 12, 19, 12, 0, 0);
      var currentNow = t0.add(const Duration(minutes: 2));
      var guideOpen = true;
      var closedCount = 0;

      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => currentNow,
        isAndroidFn: () => false,
        shouldApplyPoliciesFn: () => true,
        isEnforcementActiveFn: () async => true,
        getOpenWindowsFn: () async => const [
          OpenBrowserWindowSnapshot(
            family: 'edge',
            title: 'New Tab - Microsoft Edge',
            pid: 1234,
            isPrivate: false,
            isForeground: true,
          ),
        ],
        getExtensionReportsFn: () async => const {},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (fam, {required privateOnly}) async {
          closedCount++;
          return true;
        },
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {},
        onReinstallPressedFn: (_) async {},
        lastInstallAtFn: () => null,
        isGuideOpenFn: () => guideOpen,
        guideOpenedAtFn: () => t0,
      );

      await guard.checkAndEnforce();
      expect(closedCount, 0);

      // Advance past 20s startup grace, close guide -> browser must be closed.
      currentNow = t0.add(const Duration(minutes: 3));
      guideOpen = false;
      await guard.checkAndEnforce();
      expect(closedCount, 1);
    });
  });

  group('W-EXT-UNPACKED mini 2: guide & reinstall flow (unit + widget)', () {
    test('7. guide_windows_opens_explorer_and_edge_or_chrome', () async {
      final fakeWin = _FakeWinServices(_sampleWinBrowsers());
      final tmp = await Directory.systemTemp.createTemp('chronos_w_guide_');
      addTearDown(() => tmp.delete(recursive: true));

      final launched = <({String exe, List<String> args})>[];
      final dir = await BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(
        isEdge: true,
        isWindowsOverride: true,
        homeOverride: tmp.path,
        localAppDataOverride: tmp.path,
        windowsServices: fakeWin,
        processStarterOverride: (exe, args) async {
          launched.add((exe: exe, args: args));
        },
      );

      expect(launched.any((c) => c.exe.toLowerCase() == 'explorer.exe' && c.args.contains(dir)), isTrue);
      expect(
        launched.any((c) => c.exe.toLowerCase().contains('msedge.exe') && c.args.contains('edge://extensions')),
        isTrue,
      );

      launched.clear();
      await BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(
        isEdge: false,
        isWindowsOverride: true,
        homeOverride: tmp.path,
        localAppDataOverride: tmp.path,
        windowsServices: fakeWin,
        processStarterOverride: (exe, args) async {
          launched.add((exe: exe, args: args));
        },
      );
      expect(launched.any((c) => c.exe.toLowerCase() == 'explorer.exe'), isTrue);
      expect(
        launched.any((c) => c.exe.toLowerCase().contains('chrome.exe') && c.args.contains('chrome://extensions')),
        isTrue,
      );
    });

    test('8. reinstall_on_windows_opens_explorer_browser_and_guide_dialog', () async {
      final fakeWin = _FakeWinServices(_sampleWinBrowsers());
      final tmp = await Directory.systemTemp.createTemp('chronos_w_reinstall_');
      addTearDown(() => tmp.delete(recursive: true));

      final launched = <({String exe, List<String> args})>[];
      final dialogCalls = <bool>[];
      BrowserExtensionInstaller.showGuideDialogHandler = ({
        DetectedBrowser? browser,
        bool isEdge = false,
      }) async {
        dialogCalls.add(isEdge);
      };

      await BrowserExtensionInstaller.openReinstallForBrowser(
        'edge',
        isWindowsOverride: true,
        homeOverride: tmp.path,
        localAppDataOverride: tmp.path,
        windowsServices: fakeWin,
        skipInstallAllForTest: true,
        processStarterOverride: (exe, args) async {
          launched.add((exe: exe, args: args));
        },
      );

      expect(launched.any((c) => c.exe.toLowerCase() == 'explorer.exe'), isTrue);
      expect(
        launched.any((c) => c.exe.toLowerCase().contains('msedge.exe') && c.args.contains('edge://extensions')),
        isTrue,
      );
      expect(dialogCalls, [true]);

      launched.clear();
      dialogCalls.clear();
      await BrowserExtensionInstaller.openReinstallForBrowser(
        'chrome',
        isWindowsOverride: true,
        homeOverride: tmp.path,
        localAppDataOverride: tmp.path,
        windowsServices: fakeWin,
        skipInstallAllForTest: true,
        processStarterOverride: (exe, args) async {
          launched.add((exe: exe, args: args));
        },
      );
      expect(launched.any((c) => c.exe.toLowerCase() == 'explorer.exe'), isTrue);
      expect(
        launched.any((c) => c.exe.toLowerCase().contains('chrome.exe') && c.args.contains('chrome://extensions')),
        isTrue,
      );
      expect(dialogCalls, [false]);
    });

    test('9. reinstall_on_linux_does_not_open_explorer_or_win_dialog', () async {
      final fakeWin = _FakeWinServices([
        DetectedBrowser(
          id: 'chrome',
          name: 'Google Chrome',
          family: 'chromium',
          executable: 'google-chrome',
          configDir: '/home/dev/.config/google-chrome',
        ),
      ]);
      final tmp = await Directory.systemTemp.createTemp('chronos_l_reinstall_');
      addTearDown(() => tmp.delete(recursive: true));

      final launched = <({String exe, List<String> args})>[];
      var dialogCalled = false;
      BrowserExtensionInstaller.showGuideDialogHandler = ({
        DetectedBrowser? browser,
        bool isEdge = false,
      }) async {
        dialogCalled = true;
      };

      await BrowserExtensionInstaller.openReinstallForBrowser(
        'chrome',
        isWindowsOverride: false,
        homeOverride: tmp.path,
        localAppDataOverride: tmp.path,
        windowsServices: fakeWin,
        skipInstallAllForTest: true,
        processStarterOverride: (exe, args) async {
          launched.add((exe: exe, args: args));
        },
      );

      expect(launched.any((c) => c.exe.toLowerCase() == 'explorer.exe'), isFalse);
      expect(dialogCalled, isFalse);
    });

    test('10. guide_dev_windows_prepares_unpacked_dir_and_launches', () async {
      final fakeWin = _FakeWinServices(_sampleWinBrowsers());
      final tmp = await Directory.systemTemp.createTemp('chronos_w_dev_');
      addTearDown(() => tmp.delete(recursive: true));

      final dir = await BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(
        isEdge: true,
        isWindowsOverride: true,
        homeOverride: tmp.path,
        localAppDataOverride: tmp.path,
        windowsServices: fakeWin,
        processStarterOverride: (_, _) async {},
      );

      final sep = dir.contains(r'\') ? r'\' : '/';
      expect(File('$dir${sep}manifest.json').existsSync(), isTrue);
    });

    testWidgets('11. guide_dialog_shows_steps_copy_button_and_tracks_open_close_grace', (tester) async {
      appLocale.value = const Locale('pt');
      await tester.pumpWidget(
        MaterialApp(
          locale: const Locale('pt'),
          supportedLocales: AppLocalizations.supportedLocales,
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          home: Builder(
            builder: (context) => Scaffold(
              body: ElevatedButton(
                onPressed: () => showChromeGuideDialog(context, isEdge: true),
                child: const Text('Open Guide'),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(BrowserExtensionGuard.isGuideOpen, isFalse);

      await tester.tap(find.text('Open Guide'));
      await tester.pumpAndSettle();

      expect(BrowserExtensionGuard.isGuideOpen, isTrue);
      expect(BrowserExtensionGuard.guideOpenedAt, isNotNull);
      expect(find.textContaining('Modo de desenvolvedor'), findsOneWidget);
      expect(find.textContaining('Carregar sem compactação'), findsAtLeastNWidgets(1));
      expect(find.byIcon(Icons.copy), findsOneWidget);

      await tester.tap(find.text('Fechar'));
      await tester.pumpAndSettle();

      expect(BrowserExtensionGuard.isGuideOpen, isFalse);
    });

    testWidgets('12. guide_handler_survives_locale_change_material_app_key_swap', (tester) async {
      appLocale.value = const Locale('pt');
      addTearDown(() => appLocale.value = const Locale('pt'));

      await tester.pumpWidget(
        ValueListenableBuilder<Locale>(
          valueListenable: appLocale,
          builder: (context, locale, _) => MaterialApp(
            key: ValueKey(locale.toLanguageTag()),
            locale: locale,
            supportedLocales: AppLocalizations.supportedLocales,
            localizationsDelegates: AppLocalizations.localizationsDelegates,
            home: const ChronosGuideHost(
              child: Scaffold(body: SizedBox()),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(BrowserExtensionInstaller.showGuideDialogHandler, isNotNull);

      // Swap locale -> MaterialApp gets a new ValueKey and disposes the old tree.
      appLocale.value = const Locale('en');
      await tester.pumpAndSettle();

      expect(BrowserExtensionInstaller.showGuideDialogHandler, isNotNull);
      unawaited(BrowserExtensionInstaller.showGuideDialogHandler!(isEdge: true));
      await tester.pumpAndSettle();

      expect(BrowserExtensionGuard.isGuideOpen, isTrue);
      expect(find.byIcon(Icons.copy), findsOneWidget);

      await tester.tap(find.text('Close'));
      await tester.pumpAndSettle();

      expect(BrowserExtensionGuard.isGuideOpen, isFalse);
    });

    test('13. windows_reinstall_notification_uses_custom_protocol_never_http_and_no_wait_event', () async {
      final releaseXml = WindowsPlatformServices.buildToastXml(
        title: 'Extensão ausente',
        body: 'Extensão do Chronos ausente no Microsoft Edge.',
        urgency: 'critical',
        actionLabel: 'Reinstalar extensão',
        browserFamily: 'edge',
        isDevOverride: false,
      );
      expect(releaseXml, contains('activationType="protocol"'));
      expect(releaseXml, contains('arguments="chronos-action:reinstall?browser=edge"'));
      expect(releaseXml, isNot(contains('activationType="foreground"')));
      expect(releaseXml, isNot(contains('http://')));

      final devXml = WindowsPlatformServices.buildToastXml(
        title: 'Extensão ausente',
        body: 'Extensão do Chronos ausente no Microsoft Edge.',
        urgency: 'critical',
        actionLabel: 'Reinstalar extensão',
        browserFamily: 'edge',
        isDevOverride: true,
      );
      expect(devXml, contains('activationType="protocol"'));
      expect(devXml, contains('arguments="chronos-dev-action:reinstall?browser=edge"'));
      expect(devXml, isNot(contains('http://')));

      final calls = <(String, List<String>, Map<String, String>?)>[];
      final services = WindowsPlatformServices(
        isDevOverride: false,
        processRunner: (exe, args, {environment}) async {
          calls.add((exe, args, environment));
          if (exe == 'reg.exe' && args.isNotEmpty && args.first == 'query') {
            return ProcessResult(0, 1, '', 'Not found');
          }
          return ProcessResult(0, 0, '', '');
        },
      );

      final ok = await services.sendNotification(
        title: 'Extensão ausente',
        body: 'Extensão do Chronos ausente no Microsoft Edge.',
        urgency: 'critical',
        tag: 'ext-missing:edge',
        actionLabel: 'Reinstalar extensão',
        onAction: () {},
      );
      expect(ok, isTrue);

      final psCall = calls.lastWhere((c) => c.$1 == 'powershell.exe');
      final script = psCall.$2.last;
      expect(script, isNot(contains('Wait-Event')));
      expect(script, isNot(contains('Register-ObjectEvent')));
      expect(script, isNot(contains('BalloonTipClicked')));
      expect(script, isNot(contains('Start-Process')));
      expect(psCall.$3?['CHRONOS_NOTIF_XML'], contains('chronos-action:reinstall?browser=edge'));
      expect(psCall.$3?['CHRONOS_NOTIF_XML'], isNot(contains('http://')));

      final fakeWin = _FakeWinServices(_sampleWinBrowsers());
      final tmp = await Directory.systemTemp.createTemp('chronos_w_direct_exe_');
      addTearDown(() => tmp.delete(recursive: true));
      final launched = <({String exe, List<String> args})>[];

      await BrowserExtensionInstaller.openReinstallForBrowser(
        'edge',
        isWindowsOverride: true,
        homeOverride: tmp.path,
        localAppDataOverride: tmp.path,
        windowsServices: fakeWin,
        skipInstallAllForTest: true,
        processStarterOverride: (exe, args) async {
          launched.add((exe: exe, args: args));
        },
      );

      expect(
        launched.any((c) =>
            c.exe.toLowerCase().contains('msedge.exe') &&
            !c.exe.toLowerCase().contains('cmd') &&
            !c.args.any((a) => a.startsWith('http://'))),
        isTrue,
      );
    });

    test('14. windows_toast_invalid_or_missing_browser_family_omits_action_button', () {
      for (final bad in [null, '', 'foo', 'edge;rm', 'edge"><bad/>']) {
        final xml = WindowsPlatformServices.buildToastXml(
          title: 'Extensão ausente',
          body: 'Corpo',
          urgency: 'critical',
          actionLabel: 'Reinstalar extensão',
          browserFamily: bad,
          isDevOverride: false,
        );
        expect(xml, isNot(contains('<actions')), reason: 'Should omit actions for $bad');
        expect(xml, isNot(contains('<action')), reason: 'Should omit action for $bad');
        if (bad != null && bad.isNotEmpty) {
          expect(xml, isNot(contains(bad)), reason: 'Should not leak $bad into XML');
        }
      }
    });

    test('15. windows_action_protocol_command_uses_profile_scheme_and_port_headless', () {
      expect(WindowsPlatformServices.actionSchemeForProfile(isDevOverride: false), 'chronos-action');
      expect(WindowsPlatformServices.actionSchemeForProfile(isDevOverride: true), 'chronos-dev-action');
      expect(
        WindowsPlatformServices.actionProtocolRegistryKey('chronos-action'),
        r'HKCU\Software\Classes\chronos-action',
      );
      expect(
        WindowsPlatformServices.actionProtocolCommandRegistryKey('chronos-dev-action'),
        r'HKCU\Software\Classes\chronos-dev-action\shell\open\command',
      );

      final relScriptPath = WindowsPlatformServices.actionProtocolScriptPath(
        isDevOverride: false,
        localAppDataOverride: r'C:\Users\qa\AppData\Local',
      );
      expect(relScriptPath, r'C:\Users\qa\AppData\Local\chronos\action-handler.ps1');

      final devScriptPath = WindowsPlatformServices.actionProtocolScriptPath(
        isDevOverride: true,
        localAppDataOverride: r'C:\Users\qa\AppData\Local',
      );
      expect(devScriptPath, r'C:\Users\qa\AppData\Local\chronos-dev\action-handler.ps1');

      final relCmd = WindowsPlatformServices.buildActionProtocolHandlerCommand(
        isDevOverride: false,
        localAppDataOverride: r'C:\Users\qa\AppData\Local',
      );
      expect(relCmd, startsWith('conhost.exe --headless powershell.exe '));
      expect(relCmd, contains('-WindowStyle Hidden'));
      expect(relCmd, contains('-ExecutionPolicy Bypass'));
      expect(relCmd, contains('-File'));
      expect(relCmd, isNot(contains('-Command')));
      expect(relCmd, contains('"$relScriptPath" "%1"'));

      final devCmd = WindowsPlatformServices.buildActionProtocolHandlerCommand(
        isDevOverride: true,
        localAppDataOverride: r'C:\Users\qa\AppData\Local',
      );
      expect(devCmd, startsWith('conhost.exe --headless powershell.exe '));
      expect(devCmd, contains('-File'));
      expect(devCmd, isNot(contains('-Command')));
      expect(devCmd, contains('"$devScriptPath" "%1"'));

      final relScript = WindowsPlatformServices.buildActionProtocolHandlerScript(isDevOverride: false);
      expect(relScript, contains(r'param([string]$u)'));
      expect(relScript, contains('chronos-action:reinstall'));
      expect(relScript, contains('http://127.0.0.1:4545/extension/reinstall?browser='));
      expect(relScript, isNot(contains('%1')));

      final devScript = WindowsPlatformServices.buildActionProtocolHandlerScript(isDevOverride: true);
      expect(devScript, contains(r'param([string]$u)'));
      expect(devScript, contains('chronos-dev-action:reinstall'));
      expect(devScript, contains('http://127.0.0.1:5545/extension/reinstall?browser='));

      final customScript = WindowsPlatformServices.buildActionProtocolHandlerScript(
        apiPort: 4999,
        isDevOverride: false,
      );
      expect(customScript, contains('http://127.0.0.1:4999/extension/reinstall?browser='));
    });

    test('16. windows_action_protocol_registration_is_idempotent_and_windows_only', () async {
      var nonWinCalled = false;
      final nonWinSvc = WindowsPlatformServices(
        processRunner: (_, _, {environment}) async {
          nonWinCalled = true;
          return ProcessResult(0, 0, '', '');
        },
      );
      expect(
        await WindowsPlatformServices.ensureActionProtocolOnWindows(
          isWindowsOverride: false,
          servicesOverride: nonWinSvc,
        ),
        isFalse,
      );
      expect(nonWinCalled, isFalse);

      final tmp = await Directory.systemTemp.createTemp('chronos_action_ps1_');
      addTearDown(() => tmp.delete(recursive: true));

      final regStore = <String, Map<String, String>>{};
      final regCalls = <List<String>>[];

      final winSvc = WindowsPlatformServices(
        isDevOverride: false,
        processRunner: (exe, args, {environment}) async {
          if (exe == 'reg.exe') {
            regCalls.add(List<String>.from(args));
            final verb = args[0];
            final key = args[1];
            if (verb == 'query') {
              final values = regStore[key];
              if (values == null) {
                return ProcessResult(0, 1, '', 'ERROR: The system was unable to find the specified registry key or value.');
              }
              final buf = StringBuffer('$key\n');
              values.forEach((name, data) {
                buf.writeln('    $name    REG_SZ    $data');
              });
              return ProcessResult(0, 0, buf.toString(), '');
            }
            if (verb == 'add') {
              final map = regStore.putIfAbsent(key, () => <String, String>{});
              if (args.contains('/ve')) {
                final dIdx = args.indexOf('/d');
                map['(Default)'] = args[dIdx + 1];
              } else {
                final vIdx = args.indexOf('/v');
                final dIdx = args.indexOf('/d');
                map[args[vIdx + 1]] = args[dIdx + 1];
              }
              return ProcessResult(0, 0, '', '');
            }
          }
          return ProcessResult(0, 0, '', '');
        },
      );

      final ok1 = await WindowsPlatformServices.ensureActionProtocolOnWindows(
        isWindowsOverride: true,
        servicesOverride: winSvc,
        isDevOverride: false,
        localAppDataOverride: tmp.path,
      );
      expect(ok1, isTrue);

      final expectedScriptPath = WindowsPlatformServices.actionProtocolScriptPath(
        isDevOverride: false,
        localAppDataOverride: tmp.path,
      );
      final expectedCmd = WindowsPlatformServices.buildActionProtocolHandlerCommand(
        scriptPath: expectedScriptPath,
      );
      final ps1File = File(expectedScriptPath);
      expect(await ps1File.exists(), isTrue);
      expect(
        await ps1File.readAsString(),
        WindowsPlatformServices.buildActionProtocolHandlerScript(isDevOverride: false),
      );

      final rootKey = r'HKCU\Software\Classes\chronos-action';
      final cmdKey = r'HKCU\Software\Classes\chronos-action\shell\open\command';
      expect(regStore[rootKey]?['URL Protocol'], '');
      expect(regStore[rootKey]?['(Default)'], isNotEmpty);
      expect(regStore[cmdKey]?['(Default)'], expectedCmd);

      final addsFirstRun = regCalls.where((a) => a.first == 'add').length;
      expect(addsFirstRun, 3);

      // 2nd run must be idempotent: same keys/values, 0 reg add writes, .ps1 untouched.
      regCalls.clear();
      await ps1File.setLastModified(DateTime.utc(2025, 1, 1));
      final mtimeBefore = await ps1File.lastModified();
      final ok2 = await WindowsPlatformServices.ensureActionProtocolOnWindows(
        isWindowsOverride: true,
        servicesOverride: winSvc,
        isDevOverride: false,
        localAppDataOverride: tmp.path,
      );
      expect(ok2, isTrue);
      expect(regCalls.where((a) => a.first == 'add'), isEmpty);
      expect(await ps1File.lastModified(), mtimeBefore);

      // If .ps1 content drifts, ensureActionProtocolOnWindows must rewrite it.
      await ps1File.writeAsString('# tampered or outdated');
      final ok3 = await WindowsPlatformServices.ensureActionProtocolOnWindows(
        isWindowsOverride: true,
        servicesOverride: winSvc,
        isDevOverride: false,
        localAppDataOverride: tmp.path,
      );
      expect(ok3, isTrue);
      expect(
        await ps1File.readAsString(),
        WindowsPlatformServices.buildActionProtocolHandlerScript(isDevOverride: false),
      );

      // Localized "(Padrão)" output from pt-BR Windows must also be recognized without rewriting.
      final ptPlan = WindowsPlatformServices.planActionProtocolRegistryWrites(
        rootQueryStdout: 'HKEY_CURRENT_USER\\Software\\Classes\\chronos-action\n    (Padrão)    REG_SZ    URL:Chronos Action Protocol\n    URL Protocol    REG_SZ    \n',
        rootQueryExitCode: 0,
        commandQueryStdout: 'HKEY_CURRENT_USER\\Software\\Classes\\chronos-action\\shell\\open\\command\n    (Padrão)    REG_SZ    $expectedCmd\n',
        commandQueryExitCode: 0,
        expectedDescription: 'URL:Chronos Action Protocol',
        expectedCommand: expectedCmd,
      );
      expect(ptPlan.needsWrite, isFalse);
    });

    test('17. windows_action_protocol_command_places_percent1_only_after_ps1_and_script_is_constant', () {
      final cmd = WindowsPlatformServices.buildActionProtocolHandlerCommand(
        isDevOverride: false,
        localAppDataOverride: r'C:\Users\qa\AppData\Local',
      );
      expect(cmd, contains(' -File '));
      expect(cmd, isNot(contains('-Command')));
      final fileFlagIdx = cmd.indexOf('-File ');
      final ps1Idx = cmd.indexOf('action-handler.ps1');
      final percent1Idx = cmd.indexOf('%1');
      expect(fileFlagIdx, greaterThanOrEqualTo(0));
      expect(ps1Idx, greaterThan(fileFlagIdx));
      expect(percent1Idx, greaterThan(ps1Idx));
      // %1 appears only once, at the trailing argument position after the .ps1 path.
      expect(cmd.indexOf('%1', percent1Idx + 2), -1);
      expect(cmd.substring(percent1Idx - 1), '"%1"');

      // Script content is constant for the profile and never embeds any URI/link or %1.
      final scriptA = WindowsPlatformServices.buildActionProtocolHandlerScript(isDevOverride: false);
      final scriptB = WindowsPlatformServices.buildActionProtocolHandlerScript(isDevOverride: false);
      expect(scriptA, equals(scriptB));
      expect(scriptA, isNot(contains('%1')));
      expect(scriptA, startsWith(r'param([string]$u)'));
    });

    test('18. windows_action_protocol_regex_from_ps1_accepts_valid_and_rejects_malicious_links', () {
      final script = WindowsPlatformServices.buildActionProtocolHandlerScript(isDevOverride: false);
      final matchLineRe = RegExp(r"\$u\s+-match\s+'([^']+)'");
      final m = matchLineRe.firstMatch(script);
      expect(m, isNotNull, reason: 'Expected -match regex inside .ps1 script');
      final ps1Pattern = m!.group(1)!;
      expect(ps1Pattern, WindowsPlatformServices.actionProtocolUriRegexPattern(isDevOverride: false));

      final dartRe = RegExp(ps1Pattern, caseSensitive: false);

      // Valid links for supported browser families must match and capture family.
      for (final fam in ['chrome', 'edge', 'brave', 'chromium', 'firefox']) {
        final valid = 'chronos-action:reinstall?browser=$fam';
        final validMatch = dartRe.firstMatch(valid);
        expect(validMatch, isNotNull, reason: 'Expected valid link $valid to match');
        expect(validMatch!.group(1), fam);
      }

      // Malicious / invalid links must NEVER match the .ps1 regex.
      final maliciousAndInvalid = [
        "chronos-action:x';calc;'",
        "chronos-action:reinstall?browser=edge';calc;'",
        r'chronos-action:$(calc)',
        r'chronos-action:reinstall?browser=$(calc)',
        'chronos-action:"&calc&"',
        'chronos-action:reinstall?browser=edge"&calc&"',
        'chronos-action:`calc`',
        'chronos-action:reinstall?browser=`calc`',
        'chronos-action:reinstall?browser=edge ',
        'chronos-action:reinstall?browser= edge',
        'chronos-action:reinstall?browser=edge foo',
        'chronos-action:reinstall?browser=edge\n',
        'chronos-action:reinstall?browser=edge\r\n',
        'chronos-action:reinstall?browser=edge\ncalc',
        'chronos-action:reinstall?browser=opera',
        'chronos-action:reinstall?browser=',
        'chronos-dev-action:reinstall?browser=edge',
        'http://127.0.0.1:4545/extension/reinstall?browser=edge',
        'https://example.com/reinstall?browser=edge',
        '',
      ];
      for (final bad in maliciousAndInvalid) {
        expect(dartRe.hasMatch(bad), isFalse, reason: 'Malicious/invalid link must NOT match: $bad');
      }
    });
  });
}
