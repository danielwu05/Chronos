import 'dart:io';

import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/main.dart' show HomeScreen;
import 'package:chronos_app/src/rust/api/history.dart';
import 'package:chronos_app/src/rust/api/simple.dart' show OnboardingStateDto;
import 'package:chronos_app/src/rust/frb_generated.dart';

import '../support/fake_rust_api.dart';

Widget _buildHome() {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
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
  );
}

void main() {
  final fakeApi = FakeRustLibApi(
    streak: const StreakDto(current: 3, best: 7),
  );
  setUpAll(() => RustLib.initMock(api: fakeApi));
  setUp(() {
    PlatformServices.setTestOverride(
      LinuxPlatformServices(
        processRunner: (_, _) async => ProcessResult(0, 1, '', ''),
      ),
    );
  });
  tearDown(() => PlatformServices.setTestOverride(null));

  testWidgets('displays default streak on home screen today card', (tester) async {
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
    });
    fakeApi.streak = const StreakDto(current: 3, best: 7);
    await tester.pumpWidget(_buildHome());
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pump(const Duration(milliseconds: 300));

    expect(find.text('🔥 3 dias seguidos na meta · recorde 7'), findsOneWidget);

    await tester.pumpWidget(const SizedBox());
    await tester.pump();
  });

  testWidgets('displays singular day streak for current == 1', (tester) async {
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
    });
    fakeApi.streak = const StreakDto(current: 1, best: 5);
    await tester.pumpWidget(_buildHome());
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pump(const Duration(milliseconds: 300));

    expect(find.text('🔥 1 dia seguido na meta · recorde 5'), findsOneWidget);

    await tester.pumpWidget(const SizedBox());
    await tester.pump();
  });

  testWidgets('displays zero days streak when streak is reset', (tester) async {
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
    });
    fakeApi.streak = const StreakDto(current: 0, best: 10);
    await tester.pumpWidget(_buildHome());
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pump(const Duration(milliseconds: 300));

    expect(find.text('🔥 0 dias seguidos na meta · recorde 10'), findsOneWidget);

    await tester.pumpWidget(const SizedBox());
    await tester.pump();
  });
}
