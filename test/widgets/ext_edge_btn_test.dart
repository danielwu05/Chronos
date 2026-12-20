import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _wrap(Widget child) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
    home: Scaffold(body: child),
  );
}

DetectedBrowser _chrome() => DetectedBrowser(
      id: 'chrome',
      name: 'Google Chrome',
      family: 'chromium',
      executable: r'C:\Program Files\Google\Chrome\Application\chrome.exe',
      configDir: r'C:\Users\u\AppData\Local\Google\Chrome\User Data',
    );

DetectedBrowser _edge() => DetectedBrowser(
      id: 'edge',
      name: 'Microsoft Edge',
      family: 'chromium',
      executable: r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe',
      configDir: r'C:\Users\u\AppData\Local\Microsoft\Edge\User Data',
    );

void main() {
  testWidgets('1. ManualBrowserFallbackTile with Chrome + Edge: tapping Edge calls ONLY onShowEdgeGuide',
      (tester) async {
    int chromeCalls = 0;
    int edgeCalls = 0;

    await tester.pumpWidget(
      _wrap(
        ManualBrowserFallbackTile(
          browsers: [_chrome(), _edge()],
          guardStatus: const ChronosGuardStatus(
            isInstalled: true,
            isRunning: true,
            isChromeProtected: true,
            isChromiumProtected: true,
            isFirefoxProtected: true,
          ),
          isWindowsOverride: true,
          onFeedback: (_, _) {},
          onShowChromeGuide: () => chromeCalls++,
          onShowEdgeGuide: () => edgeCalls++,
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.byType(ExpansionTile));
    await tester.pumpAndSettle();

    await tester.tap(find.text(tr.winAtivarNoEdgeManual));
    await tester.pumpAndSettle();

    expect(edgeCalls, 1);
    expect(chromeCalls, 0);
  });

  test('2. BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(isEdge: true) uses msedge.exe',
      () async {
    final launched = <String>[];
    await BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(
      isEdge: true,
      processStarterOverride: (exe, args) async {
        launched.add(exe);
      },
    );
    expect(launched.any((e) => e.toLowerCase().contains('msedge.exe') || e.toLowerCase().contains('edge')), isTrue);
  });

  testWidgets('3. ManualBrowserFallbackTile with ONLY Edge (no Chrome): Edge button calls onShowEdgeGuide',
      (tester) async {
    int chromeCalls = 0;
    int edgeCalls = 0;

    await tester.pumpWidget(
      _wrap(
        ManualBrowserFallbackTile(
          browsers: [_edge()],
          guardStatus: const ChronosGuardStatus(
            isInstalled: true,
            isRunning: true,
            isChromeProtected: true,
            isChromiumProtected: true,
            isFirefoxProtected: true,
          ),
          isWindowsOverride: true,
          onFeedback: (_, _) {},
          onShowChromeGuide: () => chromeCalls++,
          onShowEdgeGuide: () => edgeCalls++,
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.byType(ExpansionTile));
    await tester.pumpAndSettle();

    await tester.tap(find.text(tr.winAtivarNoEdgeManual));
    await tester.pumpAndSettle();

    expect(edgeCalls, 1);
    expect(chromeCalls, 0);
  });

  testWidgets('4. ManualBrowserFallbackTile with Chrome + Edge: tapping Chrome calls ONLY onShowChromeGuide',
      (tester) async {
    int chromeCalls = 0;
    int edgeCalls = 0;

    await tester.pumpWidget(
      _wrap(
        ManualBrowserFallbackTile(
          browsers: [_chrome(), _edge()],
          guardStatus: const ChronosGuardStatus(
            isInstalled: true,
            isRunning: true,
            isChromeProtected: true,
            isChromiumProtected: true,
            isFirefoxProtected: true,
          ),
          isWindowsOverride: true,
          onFeedback: (_, _) {},
          onShowChromeGuide: () => chromeCalls++,
          onShowEdgeGuide: () => edgeCalls++,
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.byType(ExpansionTile));
    await tester.pumpAndSettle();

    await tester.tap(find.text(tr.winAtivarNoChromeManualLoja));
    await tester.pumpAndSettle();

    expect(chromeCalls, 1);
    expect(edgeCalls, 0);
  });
}
