// Início, two-column layout: the primary card (detected group / live monitor) and the
// Pomodoro card must share the same width and height.
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/main.dart' show HomeScreen;
import 'package:chronos_app/src/rust/api/simple.dart' show OnboardingStateDto;
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/pomodoro_card.dart';

import '../support/fake_rust_api.dart';

void main() {
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));

  for (final size in const [Size(1366, 768), Size(1920, 1080), Size(2560, 1080)]) {
    testWidgets('primary card and Pomodoro have the same size at ${size.width.toInt()}x${size.height.toInt()}',
        (tester) async {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      for (final style in ChronosStyleId.values) {
        await tester.pumpWidget(MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(style).toThemeData(Brightness.light),
          home: HomeScreen(
            isDbReady: true,
            onboardingState: const OnboardingStateDto(
              isOnboarded: true,
              appMode: 'SELF_CONTROL',
              deviceRole: 'NONE',
              deviceId: 'fake-device-1',
              pairingCode: '123456',
              isPaired: false,
              pairingPayloadQr: '',
            ),
            onResetOnboarding: () {},
          ),
        ));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 300));
        await tester.pump(const Duration(milliseconds: 300));
        expect(tester.takeException(), isNull);

        final pomodoro = find.byType(PomodoroCard);
        expect(pomodoro, findsOneWidget);
        final row = find.ancestor(of: pomodoro, matching: find.byType(IntrinsicHeight)).first;
        final halves = find.descendant(of: row, matching: find.byType(Expanded));
        final primaryRect = tester.getRect(halves.first);
        final pomodoroRect = tester.getRect(pomodoro);
        expect(primaryRect.width, closeTo(pomodoroRect.width, 0.5), reason: '${style.name} width');
        expect(primaryRect.height, closeTo(pomodoroRect.height, 0.5), reason: '${style.name} height');
        expect(primaryRect.top, closeTo(pomodoroRect.top, 0.5), reason: '${style.name} top');
      }
    });
  }
}
