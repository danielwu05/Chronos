import 'dart:async';

import 'package:chronos_app/services/pomodoro_tile_bridge.dart';
import 'package:chronos_app/src/rust/api/pomodoro.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

PomodoroStateDto _state(String phase, {int cycle = 0, int total = 4, int remaining = 0, int focus = 25, int brk = 5}) =>
    PomodoroStateDto(
      phase: phase,
      cycle: cycle,
      totalCycles: total,
      remainingSeconds: PlatformInt64Util.from(remaining),
      focusMinutes: focus,
      breakMinutes: brk,
    );

class _FakeApi extends FakeRustLibApi {
  PomodoroStateDto current = _state('OFF');
  int startCalls = 0;
  int stopCalls = 0;
  int? startFocus;
  int? startBreak;
  int? startCycles;
  bool antiCheat = false;

  void reset() {
    current = _state('OFF');
    startCalls = 0;
    stopCalls = 0;
    startFocus = startBreak = startCycles = null;
    antiCheat = false;
  }

  @override
  Future<PomodoroStateDto> crateApiPomodoroGetPomodoroState() async => current;

  @override
  Future<PomodoroActionResult> crateApiPomodoroStartPomodoro({
    required int focusMinutes,
    required int breakMinutes,
    required int cycles,
  }) async {
    startCalls++;
    startFocus = focusMinutes;
    startBreak = breakMinutes;
    startCycles = cycles;
    current = _state('FOCUS', cycle: 1, total: cycles, remaining: focusMinutes * 60, focus: focusMinutes, brk: breakMinutes);
    return PomodoroActionResult(success: true, error: '', state: current);
  }

  @override
  Future<PomodoroActionResult> crateApiPomodoroStopPomodoro() async {
    stopCalls++;
    if (antiCheat) {
      return PomodoroActionResult(success: false, error: 'anti_cheat', state: current);
    }
    current = _state('OFF');
    return PomodoroActionResult(success: true, error: '', state: current);
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final fake = _FakeApi();

  setUpAll(() => RustLib.initMock(api: fake));
  setUp(fake.reset);

  group('PomodoroTileBridge (canal tile:start / tile:stop)', () {
    test('tile:start usa a última configuração (30/10/3) pelo mesmo startPomodoro do botão', () async {
      fake.current = _state('OFF', total: 3, focus: 30, brk: 10);
      final bridge = PomodoroTileBridge();

      final r = await bridge.handle(const MethodCall('tile:start')) as Map;

      expect(fake.startCalls, 1);
      expect(fake.startFocus, 30);
      expect(fake.startBreak, 10);
      expect(fake.startCycles, 3);
      expect(r['success'], true);
      expect(r['phase'], 'FOCUS');
      expect(r['remainingSeconds'], 1800);
    });

    test('tile:start com padrão 25/5/4', () async {
      final bridge = PomodoroTileBridge();
      await bridge.handle(const MethodCall('tile:start'));
      expect([fake.startFocus, fake.startBreak, fake.startCycles], [25, 5, 4]);
    });

    test('tile:start com Pomodoro já rodando não reinicia', () async {
      fake.current = _state('BREAK', cycle: 1, remaining: 120);
      final bridge = PomodoroTileBridge();

      final r = await bridge.handle(const MethodCall('tile:start')) as Map;

      expect(fake.startCalls, 0);
      expect(r['success'], true);
      expect(r['phase'], 'BREAK');
    });

    test('tile:stop chama stopPomodoro e devolve estado desligado', () async {
      fake.current = _state('FOCUS', cycle: 1, remaining: 600);
      final bridge = PomodoroTileBridge();

      final r = await bridge.handle(const MethodCall('tile:stop')) as Map;

      expect(fake.stopCalls, 1);
      expect(r['success'], true);
      expect(r['phase'], 'OFF');
    });

    test('tile:stop respeita o Anti-Burla: erro "anti_cheat" e fase continua FOCUS', () async {
      fake.current = _state('FOCUS', cycle: 2, remaining: 1234);
      fake.antiCheat = true;
      final bridge = PomodoroTileBridge();

      final r = await bridge.handle(const MethodCall('tile:stop')) as Map;

      expect(fake.stopCalls, 1);
      expect(r['success'], false);
      expect(r['error'], 'anti_cheat');
      expect(r['phase'], 'FOCUS');
      expect(r['remainingSeconds'], 1234);
    });

    test('método desconhecido lança MissingPluginException', () async {
      final bridge = PomodoroTileBridge();
      expect(
        () => bridge.handle(const MethodCall('tile:xyz')),
        throwsA(isA<MissingPluginException>()),
      );
    });

    test('register() liga o handler ao canal chronos/tile', () async {
      fake.current = _state('FOCUS', cycle: 1, remaining: 600);
      PomodoroTileBridge(channel: const MethodChannel('chronos/tile')).register();

      final done = Completer<ByteData?>();
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.handlePlatformMessage(
        'chronos/tile',
        const StandardMethodCodec().encodeMethodCall(const MethodCall('tile:stop')),
        done.complete,
      );
      final reply = await done.future;

      expect(fake.stopCalls, 1);
      final decoded = const StandardMethodCodec().decodeEnvelope(reply!) as Map;
      expect(decoded['success'], true);
      expect(decoded['phase'], 'OFF');
    });
  });
}
