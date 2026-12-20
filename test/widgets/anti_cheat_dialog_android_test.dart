import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _wrapDialog(Widget child) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('en'),
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
    home: Scaffold(body: child),
  );
}

void main() {
  tearDown(() {
    ChronosProfile.isDevOverride = null;
  });

  testWidgets('B-8(a): challenge blocks pasting and burst input while allowing human typing', (tester) async {
    const challenge = 'Type slowly here';
    var now = DateTime(2026, 11, 26, 12, 0, 0);
    var disabledWith = '';

    await tester.pumpWidget(
      _wrapDialog(
        AntiCheatDialog(
          onStateChanged: () {},
          isAndroidOverride: true,
          challengeClockOverride: () => now,
          getAntiCheatStateOverride: () async => const AntiCheatStateDto(
            isActive: true,
            mode: 'CHALLENGE',
            nukeRemainingSeconds: 0,
            challengeText: challenge,
          ),
          getOnboardingStateOverride: () async => const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'SELF_CONTROL',
            deviceRole: 'NONE',
            deviceId: 'D1',
            pairingCode: 'P1',
            isPaired: false,
            pairingPayloadQr: '',
          ),
          disableAntiCheatOverride: ({required verificationToken}) async {
            disabledWith = verificationToken;
            return const ActionFeedback(success: true, message: 'ok');
          },
          deactivateAndroidDeviceAdminOverride: () async => true,
        ),
      ),
    );
    await tester.pumpAndSettle();

    // 1. Multi-character paste (even 2 chars on a real challenge) is rejected
    await tester.enterText(find.byType(TextField), 'Ty');
    await tester.pumpAndSettle();
    expect(find.text(tr.colarNaoEPermitidoDigiteO), findsOneWidget);
    expect(tester.widget<TextField>(find.byType(TextField)).controller?.text, isEmpty);

    // 2. Rapid burst input (simulating adb input text / macro < 25ms/char) is rejected
    var typed = '';
    for (var i = 0; i < 7; i++) {
      now = now.add(const Duration(milliseconds: 5));
      typed += challenge[i];
      await tester.enterText(find.byType(TextField), typed);
      await tester.pump();
    }
    await tester.pumpAndSettle();
    expect(find.text(tr.colarNaoEPermitidoDigiteO), findsOneWidget);
    expect(tester.widget<TextField>(find.byType(TextField)).controller?.text, isEmpty);

    // 3. Normal human typing (>= 40ms/char) succeeds and unlocks
    typed = '';
    for (var i = 0; i < challenge.length; i++) {
      now = now.add(const Duration(milliseconds: 45));
      typed += challenge[i];
      await tester.enterText(find.byType(TextField), typed);
      await tester.pump();
    }
    await tester.pumpAndSettle();

    await tester.tap(find.text(tr.destravarAntiCheat));
    await tester.pumpAndSettle();
    expect(disabledWith, challenge);
  });

  testWidgets('B-8(b): Android deactivates Device Admin on Self-Control unlock, keeps it in Parental',
      (tester) async {
    tester.view.physicalSize = const Size(1280, 960);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    var deactivatedCount = 0;
    var requestedCount = 0;
    var active = false;
    var appMode = 'SELF_CONTROL';

    Future<void> pumpHost() async {
      await tester.pumpWidget(
        _wrapDialog(
          Builder(
            builder: (context) => ElevatedButton(
              onPressed: () => showDialog<bool>(
                context: context,
                builder: (_) => AntiCheatDialog(
                  onStateChanged: () {},
                  isAndroidOverride: true,
                  isAndroidDeviceAdminActiveOverride: () async => false,
                  requestAndroidDeviceAdminOverride: () async {
                    requestedCount++;
                    return true;
                  },
                  deactivateAndroidDeviceAdminOverride: () async {
                    deactivatedCount++;
                    return true;
                  },
                  getAntiCheatStateOverride: () async => AntiCheatStateDto(
                    isActive: active,
                    mode: active ? 'CHALLENGE' : 'OFF',
                    nukeRemainingSeconds: 0,
                    challengeText: 'ab',
                  ),
                  getOnboardingStateOverride: () async => OnboardingStateDto(
                    isOnboarded: true,
                    appMode: appMode,
                    deviceRole: 'NONE',
                    deviceId: 'D1',
                    pairingCode: 'P1',
                    isPaired: false,
                    pairingPayloadQr: '',
                  ),
                  enableAntiCheatOverride: ({required mode, nukeSeconds}) async {
                    active = true;
                    return const ActionFeedback(success: true, message: 'ok');
                  },
                  disableAntiCheatOverride: ({required verificationToken}) async {
                    active = false;
                    return const ActionFeedback(success: true, message: 'ok');
                  },
                ),
              ),
              child: const Text('open_dialog'),
            ),
          ),
        ),
      );
    }

    await pumpHost();
    await tester.tap(find.text('open_dialog'));
    await tester.pumpAndSettle();

    // Activate Anti-Bypass -> requests Device Admin if inactive
    await tester.tap(find.text(tr.ativarAntiCheatRestrito));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.entendiAtivar));
    await tester.pumpAndSettle();
    expect(requestedCount, 1);
    expect(active, isTrue);

    // Reopen and unlock in SELF_CONTROL -> deactivates Device Admin
    await tester.tap(find.text('open_dialog'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'ab');
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.destravarAntiCheat));
    await tester.pumpAndSettle();
    expect(deactivatedCount, 1);

    // Unlock in PARENTAL -> keeps Device Admin active
    active = true;
    appMode = 'PARENTAL';
    await tester.tap(find.text('open_dialog'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'ab');
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.destravarAntiCheat));
    await tester.pumpAndSettle();
    expect(deactivatedCount, 1);
  });

  testWidgets('B-8(c): Debug turn-off button only exists in dev builds, never in release', (tester) async {
    Future<void> pumpDialog() async {
      await tester.pumpWidget(
        _wrapDialog(
          AntiCheatDialog(
            onStateChanged: () {},
            isAndroidOverride: true,
            getAntiCheatStateOverride: () async => const AntiCheatStateDto(
              isActive: true,
              mode: 'CHALLENGE',
              nukeRemainingSeconds: 0,
              challengeText: 'ab',
            ),
            getOnboardingStateOverride: () async => const OnboardingStateDto(
              isOnboarded: true,
              appMode: 'SELF_CONTROL',
              deviceRole: 'NONE',
              deviceId: 'D1',
              pairingCode: 'P1',
              isPaired: false,
              pairingPayloadQr: '',
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
    }

    // Release build -> button must not exist
    ChronosProfile.isDevOverride = false;
    await pumpDialog();
    expect(find.text(tr.debugDesativarAntiCheatImediatamente), findsNothing);

    // Dev build -> button is visible
    ChronosProfile.isDevOverride = true;
    await pumpDialog();
    expect(find.text(tr.debugDesativarAntiCheatImediatamente), findsOneWidget);
  });
}
