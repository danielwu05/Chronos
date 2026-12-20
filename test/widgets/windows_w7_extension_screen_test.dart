import 'dart:convert';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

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
  setUp(() {
    WebBlockServer.setTestExtensionConnected(null);
  });

  tearDown(() {
    WebBlockServer.setTestExtensionConnected(null);
  });

  group('Windows W7 - Extension Protection Panel & Truthful State', () {
    testWidgets('WindowsStatusSummaryBanner displays Guard, policy, and extension connection truthful states',
        (tester) async {
      // 1. Fully active state
      WebBlockServer.setTestExtensionConnected(true);
      final activeGuard = ChronosGuardStatus(
        isInstalled: true,
        isRunning: true,
        isGuardOutdated: false,
        isChromeProtected: true,
        isChromiumProtected: true,
        isFirefoxProtected: true,
        isEdgeProtected: true,
        firefoxPoliciesApplied: ['C:\\Program Files\\Mozilla Firefox'],
        hostsActive: true,
        hostsDomainsCount: 10,
        contractActive: false,
        contractMode: null,
      );

      await tester.pumpWidget(
        _wrap(WindowsStatusSummaryBanner(
          guardStatus: activeGuard,
          isWindowsOverride: true,
        )),
      );
      await tester.pumpAndSettle();

      expect(find.text('Windows — Estado da Proteção'), findsOneWidget);
      expect(find.textContaining('Ativo'), findsOneWidget);
      expect(find.textContaining(tr.winPoliticasConfiguradasOk), findsOneWidget);
      expect(find.textContaining(tr.winExtensaoConectadaViaLocal), findsOneWidget);

      // 2. Dev mode / missing guard service + disconnected extension
      WebBlockServer.setTestExtensionConnected(false);
      final devGuard = ChronosGuardStatus(
        isInstalled: false,
        isRunning: false,
        isGuardOutdated: false,
        isChromeProtected: false,
        isChromiumProtected: false,
        isFirefoxProtected: false,
        isEdgeProtected: false,
        firefoxPoliciesApplied: const [],
        hostsActive: false,
        hostsDomainsCount: 0,
        contractActive: false,
        contractMode: null,
      );

      await tester.pumpWidget(
        _wrap(WindowsStatusSummaryBanner(
          guardStatus: devGuard,
          isWindowsOverride: true,
        )),
      );
      await tester.pumpAndSettle();

      expect(find.textContaining('Ausente (dev)'), findsOneWidget);
      expect(find.textContaining(tr.winPoliticasNaoConfiguradas), findsOneWidget);
      expect(find.textContaining(tr.winExtensaoNaoConectada), findsOneWidget);
    });

    testWidgets('BrowserStatusChips on Windows display truthful states for Chrome, Edge, and Firefox',
        (tester) async {
      final browsers = [
        DetectedBrowser(
          id: 'chrome',
          name: 'Google Chrome',
          family: 'chromium',
          executable: r'C:\Program Files\Google\Chrome\Application\chrome.exe',
          configDir: '',
        ),
        DetectedBrowser(
          id: 'edge',
          name: 'Microsoft Edge',
          family: 'chromium',
          executable: r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe',
          configDir: '',
        ),
        DetectedBrowser(
          id: 'firefox',
          name: 'Firefox',
          family: 'firefox',
          executable: r'C:\Program Files\Mozilla Firefox\firefox.exe',
          configDir: '',
        ),
      ];

      // With policy applied on Windows, Chrome & Edge show waiting for store/browser
      final protectedGuard = ChronosGuardStatus(
        isInstalled: true,
        isRunning: true,
        isGuardOutdated: false,
        isChromeProtected: true,
        isChromiumProtected: true,
        isFirefoxProtected: true,
        isEdgeProtected: true,
        firefoxPoliciesApplied: ['C:\\Program Files\\Mozilla Firefox'],
        hostsActive: true,
        hostsDomainsCount: 5,
        contractActive: false,
        contractMode: null,
      );

      await tester.pumpWidget(
        _wrap(BrowserStatusChipsWrap(
          browsers: browsers,
          guardStatus: protectedGuard,
          isWindowsOverride: true,
        )),
      );
      await tester.pumpAndSettle();

      // Truthful: Chrome and Edge are NOT claimed as installed; they show "Aguardando loja / navegador"
      expect(find.textContaining('Google Chrome (${tr.winAguardandoLojaNavegador})'), findsOneWidget);
      expect(find.textContaining('Microsoft Edge (${tr.winAguardandoLojaNavegador})'), findsOneWidget);
      expect(find.textContaining('Firefox (${tr.winPoliticaAplicadaAbraFirefox})'), findsOneWidget);
    });

    testWidgets('showWindowsManualSetupDialog renders developer-mode actions without store buttons',
        (tester) async {
      await tester.pumpWidget(
        _wrap(Builder(
          builder: (context) => ElevatedButton(
            onPressed: () => showWindowsManualSetupDialog(
              context,
              guardStatus: null,
              browsers: [
                DetectedBrowser(
                  id: 'chrome',
                  name: 'Google Chrome',
                  family: 'chromium',
                  executable: r'C:\Program Files\Google\Chrome\Application\chrome.exe',
                  configDir: '',
                ),
              ],
            ),
            child: const Text('open_dialog'),
          ),
        )),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text('open_dialog'));
      await tester.pumpAndSettle();

      expect(find.text(tr.winConfiguracaoManualTitulo), findsOneWidget);
      expect(find.text(tr.winModoDevInstaleManualmente), findsOneWidget);
      expect(find.text(tr.winAtivarNoChromeManualLoja), findsOneWidget);
      expect(find.text(tr.winAtivarNoEdgeManual), findsOneWidget);
      expect(find.text(tr.winAtivarNoFirefoxManualXpi), findsOneWidget);
      expect(find.text(tr.abrirChromeWebStore), findsNothing);
      expect(find.text(tr.abrirEdgeAddons), findsNothing);

      await tester.tap(find.text(tr.fechar));
      await tester.pumpAndSettle();
      expect(find.text(tr.winConfiguracaoManualTitulo), findsNothing);
    });

    testWidgets('runUnifiedBrowserSetupFlow on Windows in dev mode does not pretend success and shows manual dialog',
        (tester) async {
      ChronosProfile.isDevOverride = true;
      ChronosGuardService.isWindowsOverride = true;
      String? lastFeedback;

      final winServices = WindowsPlatformServices(
        pipeSender: (pipe, line) async => jsonEncode({'success': false, 'message': 'dev mode'}),
        envOverride: {
          'ProgramFiles': r'C:\Program Files',
          'ProgramFiles(x86)': r'C:\Program Files (x86)',
          'LOCALAPPDATA': r'C:\Users\Alice\AppData\Local',
          'APPDATA': r'C:\Users\Alice\AppData\Roaming',
        },
      );
      ChronosGuardService.windowsServicesOverride = winServices;

      await tester.pumpWidget(
        _wrap(Builder(
          builder: (context) => ElevatedButton(
            onPressed: () => runUnifiedBrowserSetupFlow(
              context,
              isAntiCheatActive: false,
              isWindowsOverride: true,
              windowsServicesOverride: winServices,
              onRefresh: () async {},
              onFeedback: (m, ok) => lastFeedback = m,
            ),
            child: const Text('run_flow'),
          ),
        )),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text('run_flow'));
      await tester.pumpAndSettle();

      // Must NEVER claim success in dev mode
      expect(lastFeedback, contains(tr.winModoDevInstaleManualmente));
      // Opens the manual setup dialog automatically
      expect(find.text(tr.winConfiguracaoManualTitulo), findsOneWidget);

      ChronosProfile.isDevOverride = null;
      ChronosGuardService.isWindowsOverride = null;
      ChronosGuardService.windowsServicesOverride = null;
    });
  });
}
