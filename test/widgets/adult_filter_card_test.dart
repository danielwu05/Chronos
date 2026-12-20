import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/adult_filter_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';

import '../support/fake_rust_api.dart';

Widget _wrap(Widget child, {Locale locale = const Locale('pt')}) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: locale,
    home: Scaffold(
      body: SingleChildScrollView(
        child: child,
      ),
    ),
  );
}

class _AdultFilterFakeApi extends FakeRustLibApi {
  AdultFilterDto filter = const AdultFilterDto(
    enabled: true,
    useDomainList: true,
    safeSearch: true,
    logAttempts: false,
    allowlist: [],
    dnsProtection: false,
    dnsProvider: 'adguard',
    imageAi: true,
    screenAi: true,
    screenMode: 'cover',
    screenSensitivity: 'balanced',
    screenThresholdPorn: 0.50,
    screenThresholdHentai: 0.50,
    screenThresholdSexy: 0.60,
    screenThresholdCombined: 0.70,
    parentalForced: false,
    domainListSize: 1000,
  );
  bool antiCheatActive = false;
  bool privateBlocked = true;
  bool guestBlocked = true;
  int saveCalls = 0;
  int guestSaveCalls = 0;

  static ({double porn, double hentai, double sexy, double combined}) _preset(String s) => switch (s) {
        'explicit' => (porn: 0.60, hentai: 0.60, sexy: 0.85, combined: 0.95),
        'strict' => (porn: 0.50, hentai: 0.50, sexy: 0.40, combined: 0.55),
        _ => (porn: 0.50, hentai: 0.50, sexy: 0.60, combined: 0.70),
      };

  void reset({
    bool antiCheat = false,
    bool privateBlock = true,
    bool guestBlock = true,
    String screenMode = 'cover',
    String screenSensitivity = 'balanced',
    bool screenAi = true,
    double? porn,
    double? hentai,
    double? sexy,
    double? combined,
  }) {
    final p = _preset(screenSensitivity);
    filter = AdultFilterDto(
      enabled: true,
      useDomainList: true,
      safeSearch: true,
      logAttempts: false,
      allowlist: const [],
      dnsProtection: false,
      dnsProvider: 'adguard',
      imageAi: true,
      screenAi: screenAi,
      screenMode: screenMode,
      screenSensitivity: screenSensitivity,
      screenThresholdPorn: porn ?? p.porn,
      screenThresholdHentai: hentai ?? p.hentai,
      screenThresholdSexy: sexy ?? p.sexy,
      screenThresholdCombined: combined ?? p.combined,
      parentalForced: false,
      domainListSize: 1000,
    );
    antiCheatActive = antiCheat;
    privateBlocked = privateBlock;
    guestBlocked = guestBlock;
    saveCalls = 0;
    guestSaveCalls = 0;
  }

  @override
  bool crateApiAdultGetPrivateBrowsingBlock() => privateBlocked;

  @override
  Future<ActionFeedback> crateApiAdultSetPrivateBrowsingBlock({required bool blocked}) async {
    if (!blocked && privateBlocked && antiCheatActive) {
      return const ActionFeedback(success: false, message: 'Anti-Burla ativo');
    }
    privateBlocked = blocked;
    return const ActionFeedback(success: true, message: '');
  }

  @override
  bool crateApiAdultGetGuestModeBlock() => guestBlocked;

  @override
  Future<ActionFeedback> crateApiAdultSetGuestModeBlock({required bool blocked}) async {
    guestSaveCalls++;
    if (!blocked && guestBlocked && antiCheatActive) {
      return const ActionFeedback(
        success: false,
        message: 'Anti-Burla ativo: não é possível liberar o modo convidado agora.',
      );
    }
    guestBlocked = blocked;
    return const ActionFeedback(success: true, message: '');
  }

  @override
  bool crateApiAdultScreenAiSupported() => true;

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => filter;

  @override
  Future<ActionFeedback> crateApiAdultSaveAdultFilter({required AdultFilterDto filter}) async {
    saveCalls++;
    if (antiCheatActive && this.filter.screenMode != 'censor' && filter.screenMode == 'censor') {
      return const ActionFeedback(success: false, message: 'Anti-Burla ativo');
    }
    const eps = 1e-6;
    if (antiCheatActive &&
        (filter.screenThresholdPorn > this.filter.screenThresholdPorn + eps ||
            filter.screenThresholdHentai > this.filter.screenThresholdHentai + eps ||
            filter.screenThresholdSexy > this.filter.screenThresholdSexy + eps ||
            filter.screenThresholdCombined > this.filter.screenThresholdCombined + eps)) {
      return const ActionFeedback(success: false, message: 'Anti-Burla ativo');
    }
    this.filter = filter;
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async => AntiCheatStateDto(
        isActive: antiCheatActive,
        mode: antiCheatActive ? 'CHALLENGE' : 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      );
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  final fake = _AdultFilterFakeApi();

  // The real call runs `pkexec` (root password prompt): never in a test.
  setUpAll(() {
    ChronosGuardService.applyFamilyDnsOverride = ({required provider, required safeSearch}) async => null;
    ChronosGuardService.applyPrivateBrowsingBlockOverride = (blocked) async => null;
    ChronosGuardService.applyGuestModeBlockOverride = (blocked) async => null;
    RustLib.initMock(api: fake);
  });

  tearDown(() {
    ChronosGuardService.applyGuestModeBlockOverride = (blocked) async => null;
  });

  final modeFinder = find.byKey(const ValueKey('screen_mode_selector'));
  final sensFinder = find.byKey(const ValueKey('screen_sensitivity_selector'));

  Future<void> tapVisible(WidgetTester tester, Finder finder) async {
    await tester.ensureVisible(finder);
    await tester.pumpAndSettle();
    await tester.tap(finder);
    await tester.pumpAndSettle();
  }

  testWidgets('screen_mode selector appears and switches mode when unlocked', (tester) async {
    fake.reset(antiCheat: false, screenMode: 'cover');

    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    expect(find.text('Cobrir a tela'), findsOneWidget);
    expect(find.text('Censurar só a imagem'), findsOneWidget);

    final segBefore = tester.widget<SegmentedButton<String>>(modeFinder);
    expect(segBefore.selected, {'cover'});

    await tapVisible(tester, find.text('Censurar só a imagem'));

    expect(fake.saveCalls, 1);
    expect(fake.filter.screenMode, 'censor');
    final segAfter = tester.widget<SegmentedButton<String>>(modeFinder);
    expect(segAfter.selected, {'censor'});
  });

  testWidgets('screen_mode selector blocks loosening cover -> censor under Anti-Burla, allows tightening', (tester) async {
    fake.reset(antiCheat: true, screenMode: 'cover');

    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    final seg = tester.widget<SegmentedButton<String>>(modeFinder);
    expect(seg.selected, {'cover'});
    final censorSegment = seg.segments.firstWhere((s) => s.value == 'censor');
    expect(censorSegment.enabled, isFalse);

    await tapVisible(tester, find.text('Censurar só a imagem'));

    expect(fake.saveCalls, 0);
    expect(fake.filter.screenMode, 'cover');

    // When already in censor mode under Anti-Burla, tightening back to cover is allowed.
    fake.reset(antiCheat: true, screenMode: 'censor');
    await tester.pumpWidget(_wrap(const SizedBox.shrink()));
    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    final segCensor = tester.widget<SegmentedButton<String>>(modeFinder);
    expect(segCensor.segments.firstWhere((s) => s.value == 'cover').enabled, isTrue);

    await tapVisible(tester, find.text('Cobrir a tela'));

    expect(fake.saveCalls, 1);
    expect(fake.filter.screenMode, 'cover');
  });

  testWidgets('sensitivity selector defaults to balanced and switches freely when unlocked', (tester) async {
    fake.reset(antiCheat: false, screenSensitivity: 'balanced');

    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    expect(find.text('Sensibilidade'), findsOneWidget);
    expect(find.text('Só explícito'), findsOneWidget);
    expect(find.text('Equilibrado'), findsOneWidget);
    expect(find.text('Rigoroso'), findsOneWidget);

    expect(tester.widget<SegmentedButton<String>>(sensFinder).selected, {'balanced'});

    await tapVisible(tester, find.text('Rigoroso'));
    expect(fake.saveCalls, 1);
    expect(fake.filter.screenSensitivity, 'strict');

    await tapVisible(tester, find.text('Só explícito'));
    expect(fake.saveCalls, 2);
    expect(fake.filter.screenSensitivity, 'explicit');
  });

  testWidgets('sensitivity selector blocks lowering under Anti-Burla, allows raising', (tester) async {
    fake.reset(antiCheat: true, screenSensitivity: 'balanced');

    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    final seg = tester.widget<SegmentedButton<String>>(sensFinder);
    expect(seg.segments.firstWhere((s) => s.value == 'explicit').enabled, isFalse);
    expect(seg.segments.firstWhere((s) => s.value == 'balanced').enabled, isTrue);
    expect(seg.segments.firstWhere((s) => s.value == 'strict').enabled, isTrue);

    // Lowering balanced -> explicit is ignored
    await tapVisible(tester, find.text('Só explícito'));
    expect(fake.saveCalls, 0);
    expect(fake.filter.screenSensitivity, 'balanced');

    // Raising balanced -> strict is allowed
    await tapVisible(tester, find.text('Rigoroso'));
    expect(fake.saveCalls, 1);
    expect(fake.filter.screenSensitivity, 'strict');

    // Now balanced and explicit are both disabled
    final segAfter = tester.widget<SegmentedButton<String>>(sensFinder);
    expect(segAfter.segments.firstWhere((s) => s.value == 'explicit').enabled, isFalse);
    expect(segAfter.segments.firstWhere((s) => s.value == 'balanced').enabled, isFalse);
    expect(segAfter.segments.firstWhere((s) => s.value == 'strict').enabled, isTrue);
  });

  testWidgets('sensitivity selector localizes across pt/en/zh/zh_Hant without overflow at 360px', (tester) async {
    tester.view.devicePixelRatio = 1.0;
    tester.view.physicalSize = const Size(360, 800);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final cases = <(Locale, List<String>)>[
      (const Locale('pt'), ['Sensibilidade', 'Só explícito', 'Equilibrado', 'Rigoroso']),
      (const Locale('en'), ['Sensitivity', 'Explicit only', 'Balanced', 'Strict']),
      (const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hans'), ['灵敏度', '仅露骨内容', '均衡', '严格']),
      (const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant'), ['靈敏度', '僅露骨內容', '均衡', '嚴格']),
    ];

    for (final (locale, texts) in cases) {
      fake.reset(antiCheat: false, screenSensitivity: 'balanced');
      await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true), locale: locale));
      await tester.pumpAndSettle();
      for (final t in texts) {
        expect(find.text(t), findsAtLeastNWidgets(1), reason: 'missing $t for $locale');
      }
      expect(tester.takeException(), isNull, reason: 'overflow/exception for $locale');
    }
  });

  testWidgets('guest mode switch saves, reflects state, rolls back on guard error, and blocks off under Anti-Burla',
      (tester) async {
    final guestSwitchFinder = find.byKey(const ValueKey('guest_mode_switch'));
    final privSwitchFinder = find.byKey(const ValueKey('private_browsing_switch'));

    fake.reset(antiCheat: false, privateBlock: true, guestBlock: true);
    final applied = <bool>[];
    ChronosGuardService.applyGuestModeBlockOverride = (blocked) async {
      applied.add(blocked);
      return null;
    };

    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    expect(find.text('Bloquear guia anônima'), findsOneWidget);
    expect(find.text('Bloquear modo convidado (e novos perfis)'), findsOneWidget);
    expect(tester.widget<SwitchListTile>(privSwitchFinder).value, isTrue);
    expect(tester.widget<SwitchListTile>(guestSwitchFinder).value, isTrue);

    // Toggle guest mode OFF (allowed when Anti-Burla is off); incognito remains ON.
    await tapVisible(tester, guestSwitchFinder);
    expect(fake.guestSaveCalls, 1);
    expect(fake.guestBlocked, isFalse);
    expect(fake.privateBlocked, isTrue);
    expect(applied, [false]);
    expect(tester.widget<SwitchListTile>(guestSwitchFinder).value, isFalse);
    expect(tester.widget<SwitchListTile>(privSwitchFinder).value, isTrue);

    // Guard refusal (e.g. cancelled password) reverts saved choice and switch state.
    ChronosGuardService.applyGuestModeBlockOverride = (blocked) async => 'Autorização cancelada.';
    await tapVisible(tester, guestSwitchFinder);
    expect(fake.guestBlocked, isFalse);
    expect(tester.widget<SwitchListTile>(guestSwitchFinder).value, isFalse);

    // Anti-Burla active: turning ON is allowed, turning OFF is refused.
    fake.reset(antiCheat: true, privateBlock: true, guestBlock: false);
    ChronosGuardService.applyGuestModeBlockOverride = (blocked) async => null;
    await tester.pumpWidget(_wrap(const SizedBox.shrink()));
    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    await tapVisible(tester, guestSwitchFinder);
    expect(fake.guestBlocked, isTrue, reason: 'turning guest block ON is allowed under Anti-Burla');
    expect(tester.widget<SwitchListTile>(guestSwitchFinder).value, isTrue);

    await tapVisible(tester, guestSwitchFinder);
    expect(fake.guestBlocked, isTrue, reason: 'turning guest block OFF is refused under Anti-Burla');
    expect(tester.widget<SwitchListTile>(guestSwitchFinder).value, isTrue);
    expect(find.textContaining('Anti-Burla'), findsWidgets);
  });

  testWidgets('guest mode and incognito switches localize across pt/en/zh/zh_Hant without overflow at 360px',
      (tester) async {
    tester.view.devicePixelRatio = 1.0;
    tester.view.physicalSize = const Size(360, 800);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final cases = <(Locale, List<String>)>[
      (const Locale('pt'), ['Bloquear guia anônima', 'Bloquear modo convidado (e novos perfis)']),
      (const Locale('en'), ['Block incognito', 'Block guest mode (and new profiles)']),
      (const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hans'), ['禁用无痕模式', '禁用访客模式（及新建个人资料）']),
      (const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant'), ['停用無痕模式', '停用訪客模式（及新增設定檔）']),
    ];

    for (final (locale, texts) in cases) {
      fake.reset(antiCheat: false, privateBlock: true, guestBlock: true);
      await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true), locale: locale));
      await tester.pumpAndSettle();
      for (final t in texts) {
        expect(find.text(t), findsOneWidget, reason: 'missing $t for $locale');
      }
      expect(tester.takeException(), isNull, reason: 'overflow/exception for $locale');
    }
  });
}
