import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';

void main() {
  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  testWidgets('BrowserSetupFlowStepper renders with and without browsers without gray block background', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: const Scaffold(
          body: BrowserSetupFlowStepper(
            hasPackages: false,
            guardStatus: null,
            browsers: [],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byType(BrowserSetupFlowStepper), findsOneWidget);

    final container = tester.widget<Container>(find.descendant(
      of: find.byType(BrowserSetupFlowStepper),
      matching: find.byType(Container),
    ).first);
    final boxDecoration = container.decoration as BoxDecoration?;
    expect(boxDecoration?.color, isNull, reason: 'Stepper must not have solid background (no gray block)');

    // Now with detected browsers
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: Scaffold(
          body: BrowserSetupFlowStepper(
            hasPackages: true,
            guardStatus: const ChronosGuardStatus(
              isInstalled: true,
              isRunning: true,
              isChromeProtected: true,
              isChromiumProtected: true,
              isFirefoxProtected: true,
            ),
            browsers: [
              DetectedBrowser(
                id: 'google-chrome',
                name: 'Google Chrome',
                family: 'chromium',
                executable: '/usr/bin/google-chrome',
                configDir: '/home/user/.config/google-chrome',
              ),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byType(BrowserSetupFlowStepper), findsOneWidget);
  });

  testWidgets('GeneralSettingsView renders extensions card with empty and detected browsers', (tester) async {
    tester.view.physicalSize = const Size(1366, 1000);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
          home: Scaffold(
            body: GeneralSettingsView(
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 400));
    });
    await tester.pump();

    // Scroll to extensions section
    final extensionsTitle = find.text('Extensões dos Navegadores');
    expect(extensionsTitle, findsOneWidget);

    final stepperFinder = find.byType(BrowserSetupFlowStepper);
    expect(stepperFinder, findsOneWidget);

    final statusWrapFinder = find.byType(BrowserStatusChipsWrap);
    expect(statusWrapFinder, findsOneWidget);

    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });
}
