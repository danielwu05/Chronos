import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

void main() {
  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  testWidgets('pill hide-when-app-open switch defaults to false, loads and persists via API', (tester) async {
    appLocale.value = const Locale('pt');
    tester.view.physicalSize = const Size(1280, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var apiHideWhenAppOpen = false;
    final postedBodies = <Map<String, Object?>>[];

    await tester.runAsync(() async {
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: Scaffold(
            body: GeneralSettingsView(
              onResetOnboarding: () {},
              onSettingsChanged: () {},
              loadPillSettingsOverride: () async => {
                'success': true,
                'autoHideFullscreen': true,
                'hideWhenAppOpen': apiHideWhenAppOpen,
              },
              savePillSettingsOverride: (payload) async {
                postedBodies.add(payload);
                if (payload['hideWhenAppOpen'] is bool) {
                  apiHideWhenAppOpen = payload['hideWhenAppOpen'] as bool;
                }
              },
            ),
          ),
        ),
      );
      for (var i = 0; i < 50; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 100));
        await tester.pump();
        if (find.byKey(const Key('pill_hide_when_app_open_switch')).evaluate().isNotEmpty) {
          break;
        }
      }
    });
    await tester.pump();

    final toggleFinder = find.byKey(const Key('pill_hide_when_app_open_switch'));
    await tester.ensureVisible(toggleFinder);
    await tester.pump();

    expect(toggleFinder, findsOneWidget);
    expect(tester.widget<SwitchListTile>(toggleFinder).value, isFalse);

    await tester.tap(toggleFinder);
    await tester.pump();

    expect(tester.widget<SwitchListTile>(toggleFinder).value, isTrue);
    expect(apiHideWhenAppOpen, isTrue);
    expect(postedBodies.last, {'hideWhenAppOpen': true});

    await tester.tap(toggleFinder);
    await tester.pump();

    expect(tester.widget<SwitchListTile>(toggleFinder).value, isFalse);
    expect(apiHideWhenAppOpen, isFalse);
    expect(postedBodies.last, {'hideWhenAppOpen': false});

    // Also verify settings search matches the new option text.
    await tester.enterText(find.byType(TextField).first, 'Chronos estiver em foco');
    await tester.pump();
    expect(toggleFinder, findsOneWidget);

    await tester.pumpWidget(const SizedBox.shrink());
    for (var i = 0; i < 6; i++) {
      await tester.pump(const Duration(seconds: 2));
    }
  });
}
