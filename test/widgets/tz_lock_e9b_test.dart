import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/locked_time_format.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart'
    hide formatLockedTs, lockedDayStartUtc;
import 'package:chronos_app/src/rust/api/tamper.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/adult_filter_card.dart';
import 'package:chronos_app/widgets/collapsible_section.dart';
import 'package:chronos_app/widgets/tamper_log_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _E9bFakeApi extends FakeRustLibApi {
  List<TamperEventDto> tamperEvents = const [];
  List<AdultAttemptDto> adultAttempts = const [];

  @override
  List<TamperEventDto> crateApiTamperGetTamperEvents({required int limit}) =>
      tamperEvents;

  @override
  List<AdultAttemptDto> crateApiAdultGetAdultAttempts({required int limit}) =>
      adultAttempts;

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: true,
        useDomainList: true,
        safeSearch: true,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 1000,
      );

  @override
  Future<OnboardingStateDto> crateApiSimpleGetOnboardingState() async =>
      const OnboardingStateDto(
        isOnboarded: true,
        appMode: 'PERSONAL',
        deviceRole: 'STANDALONE',
        deviceId: 'DEV-LOCAL',
        pairingCode: '',
        isPaired: false,
        pairingPayloadQr: '',
      );
}

Widget _wrap(Widget child) => MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: Scaffold(body: SingleChildScrollView(child: child)),
    );

void main() {
  final fake = _E9bFakeApi();
  const x = 1796698800; // 2026-12-08 00:00:00 America/Sao_Paulo

  setUpAll(() {
    RustLib.initMock(api: fake);
  });

  setUp(() {
    CollapsibleSectionState.resetSessionState();
    appLocale.value = const Locale('pt');
    fake.tamperEvents = const [];
    fake.adultAttempts = const [];
    debugFormatLockedTsOverride = (_, _) => 'TRAVADO';
    debugLockedDayStartUtcOverride = (_) => x;
  });

  tearDown(() {
    debugFormatLockedTsOverride = null;
    debugLockedDayStartUtcOverride = null;
  });

  testWidgets('TamperLogCard filtros "Hoje" e "7 dias" usam lockedDayStartUtc',
      (tester) async {
    fake.tamperEvents = [
      TamperEventDto(
        atUtc: PlatformInt64Util.from(x),
        kind: 'tz_changed',
        detail: 'ev-at-X',
      ),
      TamperEventDto(
        atUtc: PlatformInt64Util.from(x - 1),
        kind: 'tz_changed',
        detail: 'ev-before-X',
      ),
      TamperEventDto(
        atUtc: PlatformInt64Util.from(x - 6 * 86400),
        kind: 'tz_changed',
        detail: 'ev-at-6d',
      ),
      TamperEventDto(
        atUtc: PlatformInt64Util.from(x - 6 * 86400 - 1),
        kind: 'tz_changed',
        detail: 'ev-before-6d',
      ),
    ];

    await tester.pumpWidget(_wrap(const TamperLogCard()));
    await tester.pumpAndSettle();

    final histBtn = find.text('Ver histórico completo');
    await tester.ensureVisible(histBtn);
    await tester.tap(histBtn);
    await tester.pumpAndSettle();

    Finder inDialog(String text) => find.descendant(
          of: find.byType(AlertDialog),
          matching: find.textContaining(text),
        );

    // Default period is "7 dias": includes X - 6*86400, excludes X - 6*86400 - 1
    expect(inDialog('ev-at-X'), findsOneWidget);
    expect(inDialog('ev-before-X'), findsOneWidget);
    expect(inDialog('ev-at-6d'), findsOneWidget);
    expect(inDialog('ev-before-6d'), findsNothing);

    await tester.tap(find.text('Hoje'));
    await tester.pumpAndSettle();

    // "Hoje": includes X, excludes X - 1
    expect(inDialog('ev-at-X'), findsOneWidget);
    expect(inDialog('ev-before-X'), findsNothing);
    expect(inDialog('ev-at-6d'), findsNothing);
    expect(inDialog('ev-before-6d'), findsNothing);
  });

  testWidgets('AdultFilterCard filtros "Hoje" e "7 dias" usam lockedDayStartUtc',
      (tester) async {
    fake.adultAttempts = [
      AdultAttemptDto(
        site: 'at-x.example',
        atUtc: PlatformInt64Util.from(x),
        method: 'lista',
      ),
      AdultAttemptDto(
        site: 'before-x.example',
        atUtc: PlatformInt64Util.from(x - 1),
        method: 'lista',
      ),
      AdultAttemptDto(
        site: 'at-6d.example',
        atUtc: PlatformInt64Util.from(x - 6 * 86400),
        method: 'lista',
      ),
      AdultAttemptDto(
        site: 'before-6d.example',
        atUtc: PlatformInt64Util.from(x - 6 * 86400 - 1),
        method: 'lista',
      ),
    ];

    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    final histBtn = find.text('Ver histórico completo');
    await tester.ensureVisible(histBtn);
    await tester.tap(histBtn);
    await tester.pumpAndSettle();

    Finder inDialog(String site) => find.descendant(
          of: find.byType(AlertDialog),
          matching: find.text(site),
        );

    // Default period is "7 dias": includes X - 6*86400, excludes X - 6*86400 - 1
    expect(inDialog('at-x.example'), findsOneWidget);
    expect(inDialog('before-x.example'), findsOneWidget);
    expect(inDialog('at-6d.example'), findsOneWidget);
    expect(inDialog('before-6d.example'), findsNothing);

    await tester.tap(find.text('Hoje'));
    await tester.pumpAndSettle();

    // "Hoje": includes X, excludes X - 1
    expect(inDialog('at-x.example'), findsOneWidget);
    expect(inDialog('before-x.example'), findsNothing);
    expect(inDialog('at-6d.example'), findsNothing);
    expect(inDialog('before-6d.example'), findsNothing);
  });

  test('lockedDayStartUtc cai para meia-noite local quando sem nucleo Rust', () {
    debugLockedDayStartUtcOverride = null;
    const utc = 1796772720;
    final d = DateTime.fromMillisecondsSinceEpoch(utc * 1000);
    final expected =
        DateTime(d.year, d.month, d.day).millisecondsSinceEpoch ~/ 1000;
    expect(lockedDayStartUtc(utc), expected);
  });
}
