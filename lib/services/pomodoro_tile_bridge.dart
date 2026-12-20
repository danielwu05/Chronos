import 'package:flutter/services.dart';

import '../src/rust/api/pomodoro.dart';

/// Ponte do bloco "Chronos foco" (painel rápido do Android).
///
/// O Kotlin chama `tile:start` / `tile:stop` no canal [channelName]. Os dois caminhos usam as
/// mesmas funções do núcleo que os botões Iniciar/Parar do app ([startPomodoro] / [stopPomodoro]),
/// então o Anti-Burla (recusa de `stop` com erro `anti_cheat`) vale igual aqui.
class PomodoroTileBridge {
  static const String channelName = 'chronos/tile';
  static final PomodoroTileBridge instance = PomodoroTileBridge();

  final MethodChannel _channel;

  PomodoroTileBridge({MethodChannel? channel}) : _channel = channel ?? const MethodChannel(channelName);

  /// Liga o handler a este motor Dart (app aberto ou motor headless do serviço).
  void register() => _channel.setMethodCallHandler(handle);

  Future<Object?> handle(MethodCall call) async {
    switch (call.method) {
      case 'tile:start':
        return _toMap(await start());
      case 'tile:stop':
        return _toMap(await stop());
      default:
        throw MissingPluginException('PomodoroTileBridge: ${call.method}');
    }
  }

  /// Inicia o foco com a última configuração usada (padrão 25/5/4). Se já há sessão, não reinicia.
  Future<PomodoroActionResult> start() async {
    final current = await getPomodoroState();
    if (current.phase != 'OFF') {
      return PomodoroActionResult(success: true, error: '', state: current);
    }
    return startPomodoro(
      focusMinutes: current.focusMinutes,
      breakMinutes: current.breakMinutes,
      cycles: current.totalCycles,
    );
  }

  Future<PomodoroActionResult> stop() => stopPomodoro();

  static Map<String, Object?> _toMap(PomodoroActionResult r) => {
        'success': r.success,
        'error': r.error,
        'phase': r.state.phase,
        'remainingSeconds': r.state.remainingSeconds.toInt(),
      };
}
