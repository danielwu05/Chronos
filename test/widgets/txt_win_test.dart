import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Future<void> _pumpGeneralSettings(
  WidgetTester tester, {
  required bool isWindows,
}) async {
  tester.view.physicalSize = const Size(1366, 2400);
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
            isWindowsOverride: isWindows,
          ),
        ),
      ),
    );
    for (var i = 0; i < 20; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 50));
      await tester.pump();
    }
  });
  await tester.pump();
  tester.takeException();
}

void main() {
  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  testWidgets('1. Windows: guard section has no Polkit, /etc/ or systemd and mentions administrador/Registro', (tester) async {
    await _pumpGeneralSettings(tester, isWindows: true);
    await tester.enterText(find.byType(TextField).first, 'administrador');
    await tester.pump();

    expect(find.textContaining('Polkit'), findsNothing);
    expect(find.textContaining('/etc/'), findsNothing);
    expect(find.textContaining('systemd'), findsNothing);
    expect(find.textContaining('administrador'), findsWidgets);

    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('2. Linux: guard section still shows Polkit button (regression)', (tester) async {
    await _pumpGeneralSettings(tester, isWindows: false);

    expect(find.textContaining('Polkit'), findsWidgets);

    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('3. Windows and Linux: no Chrome Web Store or Edge Add-ons buttons in BrowserProtectionPanel', (tester) async {
    for (final isWin in [true, false]) {
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
          home: Scaffold(
            body: SingleChildScrollView(
              child: ManualBrowserFallbackTile(
                browsers: const [],
                guardStatus: null,
                onFeedback: (_, _) {},
                isWindowsOverride: isWin,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text(tr.abrirChromeWebStore), findsNothing);
      expect(find.text(tr.abrirEdgeAddons), findsNothing);
    }
  });

  testWidgets('4. Windows: searching for "administrador" finds the guard section', (tester) async {
    await _pumpGeneralSettings(tester, isWindows: true);

    await tester.enterText(find.byType(TextField).first, 'administrador');
    await tester.pump();

    expect(find.text(tr.protecaoPermanenteDoSistemaAntiBurla), findsOneWidget);

    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });
}
