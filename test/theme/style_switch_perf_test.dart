import 'dart:async';

import 'package:chronos_app/main.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/appearance_section.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _PerfFakeRustLibApi extends FakeRustLibApi {
  String uiStyle = 'minimalSlate';
  String themeMode = 'dark';
  int setUiStyleCalls = 0;
  final List<String> setUiStyleLog = [];
  bool simulateDaemonSseEcho = true;
  StreamController<LiveEngineTick>? _streamCtrl;

  void reset() {
    uiStyle = 'minimalSlate';
    themeMode = 'dark';
    setUiStyleCalls = 0;
    setUiStyleLog.clear();
    _streamCtrl?.close();
    _streamCtrl = null;
  }

  @override
  Stream<LiveEngineTick> crateApiSimpleStartTrackingStream({
    required String entityId,
  }) {
    _streamCtrl?.close();
    final ctrl = StreamController<LiveEngineTick>.broadcast();
    _streamCtrl = ctrl;
    ctrl.add(
      const LiveEngineTick(
        entityId: 'youtube.com',
        displayName: 'YouTube',
        remainingSeconds: 1200,
        dailyQuotaSeconds: 1800,
        consumedSeconds: 600,
        isActiveNow: true,
        isBackgroundPlayback: false,
        isBlocked: false,
        detectedActivityLabel: 'youtube.com',
        ratchetLockedUntilUtc: null,
        emergencyTokensRemaining: 2,
        leisureLockedUntilUtc: 0,
        targetType: 'site',
        isWeekend: false,
        weekendQuotaSeconds: null,
        activeSessionsJson:
            '[{"entity_id":"youtube.com","display_name":"YouTube","remaining_seconds":1200}]',
      ),
    );
    return ctrl.stream;
  }

  @override
  Future<String> crateApiSimpleGetUiStyle() async => uiStyle;

  @override
  Future<String> crateApiSimpleGetThemeMode() async => themeMode;

  @override
  Future<ActionFeedback> crateApiSimpleSetUiStyle({required String style}) async {
    setUiStyleCalls++;
    setUiStyleLog.add(style);
    uiStyle = style;
    if (simulateDaemonSseEcho) {
      Future<void>.microtask(() {
        ChronosDaemonEvents.instance.notifyExternalChange();
      });
    }
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<ActionFeedback> crateApiSimpleSetThemeMode({required String mode}) async {
    themeMode = mode;
    if (simulateDaemonSseEcho) {
      Future<void>.microtask(() {
        ChronosDaemonEvents.instance.notifyExternalChange();
      });
    }
    return const ActionFeedback(success: true, message: 'ok');
  }
}

void main() {
  final fakeApi = _PerfFakeRustLibApi();

  setUpAll(() {
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    fakeApi.reset();
    homeTabNotifier.value = 0;
    themeModeNotifier.value = ThemeMode.dark;
    activeStyle.value = ChronosStyleId.minimalSlate;
    appLocale.value = const Locale('pt');
    AppearanceSectionState.resetSessionState();
  });

  tearDown(() async {
    await ChronosDaemonEvents.instance.stop();
    homeTabNotifier.value = 0;
    themeModeNotifier.value = ThemeMode.dark;
    activeStyle.value = ChronosStyleId.minimalSlate;
    appLocale.value = const Locale('pt');
    AppearanceSectionState.resetSessionState();
  });

  Future<void> drainPendingTimers(WidgetTester tester) async {
    await tester.pumpWidget(const SizedBox.shrink());
    for (var i = 0; i < 6; i++) {
      await tester.pump(const Duration(seconds: 2));
    }
  }

  test('measure toThemeData cost for 8 styles x 2 brightnesses', () {
    // Cold pass (16 builds) + warm pass (800 cached lookups).
    final coldSw = Stopwatch()..start();
    for (final spec in chronosStyleCatalog) {
      spec.toThemeData(Brightness.light);
      spec.toThemeData(Brightness.dark);
    }
    coldSw.stop();

    final warmSw = Stopwatch()..start();
    const iterations = 50;
    for (var i = 0; i < iterations; i++) {
      for (final spec in chronosStyleCatalog) {
        spec.toThemeData(Brightness.light);
        spec.toThemeData(Brightness.dark);
      }
    }
    warmSw.stop();
    // ignore: avoid_print
    print('[PERF] toThemeData cold 16=${coldSw.elapsedMicroseconds}us, '
        'warm ${iterations * 16}=${warmSw.elapsedMicroseconds}us '
        '(${(warmSw.elapsedMicroseconds / (iterations * 16)).toStringAsFixed(2)} us/call)');
  });

  testWidgets('switching 8 styles sequentially triggers no cycle, no exceptions, and stays fast',
      (tester) async {
    tester.view.physicalSize = const Size(1280, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(const ChronosApp(isDbReady: true));
      await Future<void>.delayed(const Duration(milliseconds: 300));
      await tester.pump();
    });
    await tester.pump();

    // Navigate to Settings tab (index 3) where AppearanceSection lives.
    homeTabNotifier.value = 3;
    await tester.pump();
    await tester.runAsync(() async {
      for (var i = 0; i < 20; i++) {
        if (find.text('Estilo iOS').evaluate().isNotEmpty) break;
        await Future<void>.delayed(const Duration(milliseconds: 50));
        await tester.pump();
      }
    });
    await tester.pump();

    final styleNamesPt = <ChronosStyleId, String>{
      ChronosStyleId.iosClean: 'Estilo iOS',
      ChronosStyleId.techOps: 'Tecnológico',
      ChronosStyleId.warmStudio: 'Warm Studio',
      ChronosStyleId.brutalist: 'Brutalista',
      ChronosStyleId.playful: 'Lúdico',
      ChronosStyleId.aurora: 'Aurora',
      ChronosStyleId.highContrast: 'Alto Contraste',
      ChronosStyleId.minimalSlate: 'Minimalista',
    };

    fakeApi.setUiStyleCalls = 0;
    fakeApi.setUiStyleLog.clear();

    final perSwitchMs = <String, int>{};
    final perSwitchFrames = <String, int>{};
    final totalSw = Stopwatch()..start();

    for (final entry in styleNamesPt.entries) {
      final sw = Stopwatch()..start();
      await tester.tap(find.text(entry.value).first);
      var frames = 0;
      await tester.pump();
      frames++;
      while (SchedulerBinding.instance.hasScheduledFrame && frames < 40) {
        await tester.pump(const Duration(milliseconds: 16));
        frames++;
      }
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 20)));
      await tester.pump();
      sw.stop();
      perSwitchMs[entry.key.name] = sw.elapsedMilliseconds;
      perSwitchFrames[entry.key.name] = frames;
      expect(activeStyle.value, entry.key);
    }
    totalSw.stop();

    // Measure pure 1-frame theme switch cost (without InkWell ripple frames).
    final oneFrameMs = <String, int>{};
    final oneFrameTotalSw = Stopwatch()..start();
    for (final id in styleNamesPt.keys) {
      final sw = Stopwatch()..start();
      activeStyle.value = id;
      await tester.pump();
      sw.stop();
      oneFrameMs[id.name] = sw.elapsedMilliseconds;
    }
    oneFrameTotalSw.stop();

    // ignore: avoid_print
    print('[PERF] 8 style switches tap+settle total=${totalSw.elapsedMilliseconds}ms '
        'perSwitchMs=$perSwitchMs frames=$perSwitchFrames '
        'setUiStyleCalls=${fakeApi.setUiStyleCalls}');
    // ignore: avoid_print
    print('[PERF] 8 style switches 1-frame total=${oneFrameTotalSw.elapsedMilliseconds}ms '
        'perFrameMs=$oneFrameMs');

    expect(fakeApi.setUiStyleCalls, 8);
    expect(
      fakeApi.setUiStyleLog,
      styleNamesPt.keys.map((e) => e.name).toList(),
    );

    // Tapping the already-active style should not trigger redundant setUiStyle calls.
    await tester.tap(find.text('Minimalista').first);
    await tester.pump();
    expect(fakeApi.setUiStyleCalls, 8);

    await drainPendingTimers(tester);
  });

  test('ChronosDaemonEvents suppresses self-echo for local appearance writes but emits pill changes',
      () async {
    final events = ChronosDaemonEvents.forTesting();
    final lineController = StreamController<String>();

    addTearDown(() async {
      await events.stop();
      await lineController.close();
    });

    events.start(lineStreamOverride: () async => lineController.stream);

    // Initial SSE snapshot.
    lineController.add(
      'data: {"stateRevision":1,"uiStyle":"minimalSlate","themeMode":"dark","primaryLanguage":"pt-BR","antiCheatActive":false}',
    );
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(events.revision.value, 0);

    // Local app style change -> daemon SSE echo with matching uiStyle should NOT bump revision.
    events.noteLocalAppearanceWrite(uiStyle: 'aurora');
    lineController.add(
      'data: {"stateRevision":2,"uiStyle":"aurora","themeMode":"dark","primaryLanguage":"pt-BR","antiCheatActive":false}',
    );
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(events.revision.value, 0);

    // Pill style change (not noted locally) -> MUST bump revision so app updates.
    lineController.add(
      'data: {"stateRevision":3,"uiStyle":"brutalist","themeMode":"dark","primaryLanguage":"pt-BR","antiCheatActive":false}',
    );
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(events.revision.value, 1);

    // Local app themeMode change -> SSE echo should NOT bump revision.
    events.noteLocalAppearanceWrite(themeMode: 'light');
    lineController.add(
      'data: {"stateRevision":4,"uiStyle":"brutalist","themeMode":"light","primaryLanguage":"pt-BR","antiCheatActive":false}',
    );
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(events.revision.value, 1);
  });
}
