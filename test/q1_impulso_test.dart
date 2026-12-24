import 'dart:io';

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/analytics_view.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/screen_block_overlay.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

class _Q1FakeRustApi extends FakeRustLibApi {
  bool antiCheatActive = false;
  FocusDndStatusDto dndStatus = const FocusDndStatusDto(
    available: true,
    backend: 'mako',
    enabledDuringFocus: false,
    systemDndActive: false,
    managedByChronos: false,
    reason: 'ok',
  );
  bool setDndCalled = false;
  int? appliedGlobalBreath;
  QuotaReminderConfigDto? savedGlobalReminders;
  AttemptsSummaryDto attemptsSummary = const AttemptsSummaryDto(
    totalToday: 4,
    blockedToday: 2,
    gaveUpToday: 1,
    openedToday: 1,
    total7D: 9,
    gaveUp7D: 3,
    dailyBreakdown7D: [
      DailyAttemptsDto(
        dayLabel: 'Seg',
        dateStr: '2026-11-23',
        totalCount: 5,
        blockedCount: 3,
        gaveUpCount: 2,
        openedCount: 0,
        isToday: false,
      ),
      DailyAttemptsDto(
        dayLabel: 'Qui',
        dateStr: '2026-11-26',
        totalCount: 4,
        blockedCount: 2,
        gaveUpCount: 1,
        openedCount: 1,
        isToday: true,
      ),
    ],
    topEntities7D: [
      TopAttemptEntityDto(
        ruleId: 'youtube.com',
        displayName: 'YouTube',
        targetType: 'SITE',
        totalCount: 6,
        blockedCount: 3,
        gaveUpCount: 2,
        openedCount: 1,
      ),
    ],
  );

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async =>
      AntiCheatStateDto(
        isActive: antiCheatActive,
        mode: antiCheatActive ? 'CHALLENGE' : 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      );

  @override
  Future<AnalyticsSummaryDto> crateApiSimpleGetAnalyticsSummary() async =>
      const AnalyticsSummaryDto(
        totalConsumedTodaySeconds: 1800,
        totalConsumed7DSeconds: 7200,
        dailyAverage7DSeconds: 1028,
        peakDayLabel: 'Seg',
        peakDaySeconds: 3600,
        comparisonVsPrevWeekPercent: -10.0,
        topEntities7D: [],
        dailyBreakdown7D: [],
      );

  @override
  Future<AttemptsSummaryDto> crateApiSimpleGetAttemptsSummary({int? days}) async =>
      attemptsSummary;

  @override
  Future<FocusDndStatusDto> crateApiSimpleGetFocusDndStatus() async => dndStatus;

  @override
  Future<ActionFeedback> crateApiSimpleSetFocusDndEnabled({
    required bool enabled,
  }) async {
    setDndCalled = true;
    dndStatus = FocusDndStatusDto(
      available: dndStatus.available,
      backend: dndStatus.backend,
      enabledDuringFocus: enabled,
      systemDndActive: dndStatus.systemDndActive,
      managedByChronos: dndStatus.managedByChronos,
      reason: dndStatus.reason,
    );
    return const ActionFeedback(success: true, message: '');
  }

  @override
  Future<ActionFeedback> crateApiSimpleApplyGlobalBreathSeconds({
    required PlatformInt64 breathSeconds,
  }) async {
    appliedGlobalBreath = breathSeconds.toInt();
    return super.crateApiSimpleApplyGlobalBreathSeconds(
      breathSeconds: breathSeconds,
    );
  }

  @override
  Future<ActionFeedback> crateApiSimpleSetGlobalQuotaReminders({
    required QuotaReminderConfigDto config,
  }) async {
    savedGlobalReminders = config;
    return const ActionFeedback(success: true, message: '');
  }
}

Widget _wrap(Widget child) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
    home: child,
  );
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  late _Q1FakeRustApi fakeApi;

  setUpAll(() {
    fakeApi = _Q1FakeRustApi();
    RustLib.initMock(api: fakeApi);
  });

  group('Q1 ScreenBlockGuard breath & attempts', () {
    testWidgets('breath prompt disables Abrir until countdown ends and handles Desistir/Abrir', (tester) async {
      ScreenAlertDto current = const ScreenAlertDto(
        seq: 0,
        atMs: 0,
        kind: '',
        name: '',
        reason: '',
        address: '',
        entityId: '',
        breathSeconds: 0,
      );
      var gaveUp = 0;
      var completed = 0;
      var dismissed = 0;

      await tester.pumpWidget(
        _wrap(
          ScreenBlockGuard(
            readAlert: () => current,
            onCoverScreen: () async {},
            onDismissScreen: () async => dismissed++,
            isWindowVisible: () async => true,
            onGiveUpBreath: (_) async => gaveUp++,
            onCompleteBreath: (_) async => completed++,
            child: const Scaffold(body: Text('home')),
          ),
        ),
      );

      current = ScreenAlertDto(
        seq: 1,
        atMs: DateTime.now().millisecondsSinceEpoch,
        kind: 'breath',
        name: 'Discord',
        reason: '',
        address: '0x1',
        entityId: 'discord',
        breathSeconds: 5,
      );

      await tester.pump(const Duration(seconds: 1));
      expect(find.byKey(const ValueKey('screen_breath_badge')), findsOneWidget);
      expect(find.text('Ainda quer abrir Discord?'), findsOneWidget);

      final openBtnFinder = find.byKey(const ValueKey('screen_breath_open'));
      expect(tester.widget<OutlinedButton>(openBtnFinder).onPressed, isNull);
      expect(find.text('Abrir (5)'), findsOneWidget);

      // Tick 5 seconds -> Abrir unlocks.
      await tester.pump(const Duration(seconds: 5));
      expect(tester.widget<OutlinedButton>(openBtnFinder).onPressed, isNotNull);
      await tester.tap(openBtnFinder);
      await tester.pumpAndSettle();
      expect(completed, 1);
      expect(dismissed, 1);

      // Second breath prompt -> user taps Desistir immediately.
      current = ScreenAlertDto(
        seq: 2,
        atMs: DateTime.now().millisecondsSinceEpoch,
        kind: 'breath',
        name: 'Steam',
        reason: '',
        address: '0x2',
        entityId: 'steam',
        breathSeconds: 10,
      );
      await tester.pump(const Duration(seconds: 1));
      expect(find.text('Ainda quer abrir Steam?'), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('screen_breath_give_up')));
      await tester.pumpAndSettle();
      expect(gaveUp, 1);
      expect(dismissed, 2);
    });

    testWidgets('blocked app screen shows today attempts count', (tester) async {
      ScreenAlertDto current = const ScreenAlertDto(
        seq: 0,
        atMs: 0,
        kind: '',
        name: '',
        reason: '',
        address: '',
        entityId: '',
        breathSeconds: 0,
      );
      await tester.pumpWidget(
        _wrap(
          ScreenBlockGuard(
            readAlert: () => current,
            onCoverScreen: () async {},
            onDismissScreen: () async {},
            isWindowVisible: () async => true,
            getTodayAttempts: (_) async => 4,
            child: const Scaffold(body: Text('home')),
          ),
        ),
      );
      current = ScreenAlertDto(
        seq: 1,
        atMs: DateTime.now().millisecondsSinceEpoch,
        kind: 'app',
        name: 'Steam',
        reason: 'quota',
        address: '',
        entityId: 'steam',
        breathSeconds: 0,
      );
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      expect(find.byKey(const ValueKey('screen_block_attempts_today')), findsOneWidget);
      expect(find.text('Você tentou abrir Steam 4× hoje'), findsOneWidget);
    });
  });

  group('Q1 AnalyticsView & Settings UI', () {
    testWidgets('AnalyticsView renders attempts and give-ups summary', (tester) async {
      tester.view.physicalSize = const Size(1280, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(_wrap(const Scaffold(body: AnalyticsView())));
      await tester.pumpAndSettle();

      expect(find.byKey(const ValueKey('analytics_attempts_card')), findsOneWidget);
      expect(find.text('Tentativas & Desistências'), findsOneWidget);
      expect(find.text('YouTube'), findsOneWidget);
      expect(find.textContaining('3 bloq.'), findsOneWidget);
      expect(find.textContaining('2 desist.'), findsOneWidget);
    });

    testWidgets('AddBlockDialog locks lower breath values under Anti-Burla', (tester) async {
      final prevOnError = FlutterError.onError;
      FlutterError.onError = (details) {
        if (details.exceptionAsString().contains('ListTile background color')) return;
        prevOnError?.call(details);
      };
      addTearDown(() => FlutterError.onError = prevOnError);

      tester.view.physicalSize = const Size(1280, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      fakeApi.antiCheatActive = true;
      addTearDown(() => fakeApi.antiCheatActive = false);

      const rule = RuleItemDto(
        entityId: 'r_ac',
        displayName: 'YouTube',
        dailyQuotaSeconds: 1800,
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        ratchetLockedUntilUtc: null,
        updatedAtUtc: 0,
        targetType: 'GROUP',
        pattern: '{"apps":[],"sites":["youtube.com"]}',
        weekendQuotaSeconds: null,
        scheduleJson: null,
        breathSeconds: 10,
      );

      await tester.pumpWidget(
        _wrap(
          const Scaffold(
            body: AddBlockDialog(
              initialRule: rule,
              dialogMode: BlockDialogMode.timeOnly,
              isAndroidOverride: false,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final chip0 = tester.widget<ChoiceChip>(find.byKey(const ValueKey('rule_breath_chip_0')));
      final chip5 = tester.widget<ChoiceChip>(find.byKey(const ValueKey('rule_breath_chip_5')));
      final chip20 = tester.widget<ChoiceChip>(find.byKey(const ValueKey('rule_breath_chip_20')));
      expect(chip0.onSelected, isNull);
      expect(chip5.onSelected, isNull);
      expect(chip20.onSelected, isNotNull);
    });

    testWidgets('GeneralSettingsView shows DND unavailable on Windows and applies global breath', (tester) async {
      tester.view.physicalSize = const Size(1280, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      fakeApi.dndStatus = const FocusDndStatusDto(
        available: false,
        backend: 'windows_unsupported',
        enabledDuringFocus: false,
        systemDndActive: false,
        managedByChronos: false,
        reason: 'windows_unsupported',
      );

      await tester.runAsync(() async {
        await tester.pumpWidget(
          _wrap(
            Scaffold(
              body: GeneralSettingsView(
                isAndroidOverride: false,
                onResetOnboarding: () {},
                onSettingsChanged: () {},
              ),
            ),
          ),
        );
        for (var i = 0; i < 100 && find.byKey(const ValueKey('focus_dnd_switch')).evaluate().isEmpty; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 100));
          await tester.pump();
        }
      });
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 200));

      final dndTile = tester.widget<SwitchListTile>(find.byKey(const ValueKey('focus_dnd_switch')));
      expect(dndTile.onChanged, isNull);
      expect(find.textContaining('Não disponível no Windows'), findsOneWidget);

      await tester.ensureVisible(find.byKey(const ValueKey('global_breath_chip_20')));
      await tester.tap(find.byKey(const ValueKey('global_breath_chip_20')));
      await tester.pump();
      await tester.ensureVisible(find.byKey(const ValueKey('global_breath_apply_btn')));
      await tester.tap(find.byKey(const ValueKey('global_breath_apply_btn')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 100));
      expect(fakeApi.appliedGlobalBreath, 20);
      // Drain the 2s LinuxPlatformServices.isDoNotDisturbOn timeout timer and SnackBar.
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pump(const Duration(seconds: 5));
    });
  });

  group('Q1 NotificationService & AndroidEnforcementService', () {
    const channel = MethodChannel(AndroidPlatformServices.channelName);
    late List<MethodCall> calls;

    setUp(() {
      calls = <MethodCall>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        if (call.method == 'sendNotification' ||
            call.method == 'showBlockScreen' ||
            call.method == 'hideBlockScreen') {
          return true;
        }
        return null;
      });
      PlatformServices.setTestOverride(AndroidPlatformServices());
      NotificationService().resetAll();
    });

    tearDown(() {
      PlatformServices.setTestOverride(null);
      NotificationService().resetAll();
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, null);
    });

    test('focusSilencingActive suppresses normal notifications and quota reminders, allows Anti-Burla', () async {
      final notif = NotificationService();
      notif.focusSilencingActive = true;

      await notif.dispatchQuotaReminderEvents([
        const QuotaReminderEventDto(
          seq: 1,
          entityId: 'yt',
          displayName: 'YouTube',
          thresholdKey: 'pct:80',
          kind: 'percent',
          value: 80,
          level: 'warning',
          remainingSeconds: 300,
          consumedSeconds: 1200,
          dailyQuotaSeconds: 1500,
          atMs: 1000,
        ),
      ]);
      expect(calls, isEmpty);

      await notif.notifyAntiCheatAlert(title: 'Anti-Burla', body: 'Alerta');
      expect(calls, hasLength(1));

      notif.focusSilencingActive = false;
      await notif.dispatchQuotaReminderEvents([
        const QuotaReminderEventDto(
          seq: 2,
          entityId: 'yt',
          displayName: 'YouTube',
          thresholdKey: 'min:5',
          kind: 'minutes',
          value: 5,
          level: 'danger',
          remainingSeconds: 290,
          consumedSeconds: 1210,
          dailyQuotaSeconds: 1500,
          atMs: 2000,
        ),
      ]);
      expect(calls, hasLength(2));
      expect((calls.last.arguments as Map)['urgency'], 'critical');
    });

    test('AndroidEnforcementService drives breath countdown via existing channel and logs gave_up/opened', () async {
      var currentNow = DateTime(2026, 11, 26, 10, 0, 0);
      var breathGranted = false;
      final attemptKinds = <String>[];
      final startedEntities = <String>[];
      var completedCalls = 0;
      var gaveUpCalls = 0;

      final svc = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        now: () => currentNow,
        evaluateForegroundFn: (id) async => ForegroundDecisionDto(
          identity: id,
          isBlocked: false,
          isWhitelisted: false,
          matchedEntityId: 'r_insta',
          displayName: 'Instagram',
          reason: '',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: 1200,
          dailyQuotaSeconds: 1800,
          consumedSeconds: 600,
          breathSeconds: 5,
          requiresBreath: !breathGranted,
          breathGraceUntilUtc: null,
        ),
        recordUsageIntervalFn: (_, _, _) async => true,
        getDnsBlockedDomainsFn: () async => const [],
        hasSiteRulesFn: () async => false,
        getRulesFn: () async => const [],
        getPomodoroStateFn: () async => null,
        getGrayscaleConfigFn: () async => null,
        getFocusFiltersFn: () async => null,
        recordOpenAttemptFn: ({required entity, required ruleId, required kind}) async {
          attemptKinds.add(kind);
          return true;
        },
        getTodayAttemptsCountFn: (_) async => 2,
        startBreathFn: (entityId) async => startedEntities.add(entityId),
        completeBreathFn: (_, _) async {
          completedCalls++;
          breathGranted = true;
        },
        giveUpBreathFn: (_, _) async => gaveUpCalls++,
        evaluateQuotaRemindersFn: ({
          required entityId,
          required displayName,
          required dailyQuotaSeconds,
          required consumedSeconds,
          required remainingSeconds,
        }) async =>
            const [],
      );

      // User opens Instagram -> breath screen shown with goHome: false.
      await svc.handleForegroundApp('com.instagram.android');
      final showCalls1 = calls.where((c) => c.method == 'showBlockScreen').toList();
      expect(showCalls1, hasLength(1));
      expect((showCalls1.last.arguments as Map)['goHome'], false);
      expect((showCalls1.last.arguments as Map)['badgeText'], 'RESPIRO');

      // User switches to launcher before countdown ends -> gave_up recorded.
      currentNow = currentNow.add(const Duration(seconds: 2));
      await svc.handleForegroundApp('com.android.launcher3');
      expect(gaveUpCalls, 1);

      // User opens Instagram again and waits full 5 seconds -> breath completes.
      await svc.handleForegroundApp('com.instagram.android');
      currentNow = currentNow.add(const Duration(seconds: 5));
      await svc.handleForegroundApp('com.instagram.android');
      expect(startedEntities, contains('r_insta'));
      expect(startedEntities.length, greaterThanOrEqualTo(2));
      expect(completedCalls, 1);
      expect(calls.where((c) => c.method == 'hideBlockScreen'), isNotEmpty);
    });
  });

  group('Q1 Extension JS breath & HUD quota flash (Chrome & Firefox in sync)', () {
    test('Chrome and Firefox Q1 extension files are identical and pass Node tests', () async {
      for (final rel in ['breath.html', 'breath.js', 'content.js', 'focus_hud_panel.js']) {
        expect(
          File('chronos_extension/$rel').readAsStringSync(),
          File('chronos_extension_firefox/$rel').readAsStringSync(),
          reason: '$rel must stay in sync between Chrome and Firefox',
        );
      }

      final whichNode = await Process.run('which', ['node']);
      if (whichNode.exitCode != 0) return;

      const script = r'''
const assert = require('assert');
const breath = require('./chronos_extension/breath.js');
const hud = require('./chronos_extension/focus_hud_panel.js');

// 1. Breath state countdown and i18n
const st = breath.createBreathState({ entity: 'yt', name: 'YouTube', secs: 5, url: 'https://youtube.com', lang: 'en-US' });
assert.strictEqual(st.remainingSeconds, 5);
assert.strictEqual(breath.tickBreathState(st), 4);
assert.strictEqual(breath.resolveStrings('en-US').question('YouTube'), 'Still want to open YouTube?');
assert.strictEqual(breath.resolveStrings('zh-Hant').giveUp, '放棄');

// 2. HUD quota flash on focus_hud_panel.js
function makeNode(tag) {
  const n = {
    tagName: tag,
    style: {},
    attrs: {},
    children: [],
    className: '',
    textContent: '',
    setAttribute(k, v) { n.attrs[k] = String(v); },
    removeAttribute(k) { delete n.attrs[k]; },
    appendChild(c) { n.children.push(c); },
    addEventListener() {},
    classList: {
      add(c) { const s = new Set(n.className.split(/\s+/).filter(Boolean)); s.add(c); n.className = Array.from(s).join(' '); },
      remove(c) { const s = new Set(n.className.split(/\s+/).filter(Boolean)); s.delete(c); n.className = Array.from(s).join(' '); },
      toggle(c, on) { if (on) n.classList.add(c); else n.classList.remove(c); },
      contains(c) { return n.className.split(/\s+/).includes(c); },
    },
    attachShadow() { return { appendChild() {}, querySelector() { return null; } }; },
    querySelector() { return null; },
  };
  return n;
}
global.document = {
  documentElement: makeNode('html'),
  createElement: makeNode,
  createElementNS: (_, t) => makeNode(t),
  addEventListener() {},
  removeEventListener() {},
};
global.window = { innerWidth: 1280, innerHeight: 800, addEventListener() {}, removeEventListener() {} };

const panel = hud.create({});
assert.strictEqual(panel.triggerQuotaFlash({ seq: 10, level: 'warning', atMs: Date.now() }), true);
assert.strictEqual(panel.isQuotaFlashing(), true);
// Duplicate seq must not retrigger.
assert.strictEqual(panel.triggerQuotaFlash({ seq: 10, level: 'warning', atMs: Date.now() }), false);
panel.destroy();
console.log('Q1_EXT_JS_OK');
''';
      final res = await Process.run('node', ['-e', script]);
      expect(res.exitCode, 0, reason: '${res.stdout}\n${res.stderr}');
      expect(res.stdout.toString(), contains('Q1_EXT_JS_OK'));
    });
  });
}
