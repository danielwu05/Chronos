import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/pomodoro.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/pomodoro_card.dart';

import '../support/fake_rust_api.dart';

Widget _wrap(Widget child) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    home: Scaffold(
      body: SingleChildScrollView(
        child: child,
      ),
    ),
  );
}

class _PomodoroFakeApi extends FakeRustLibApi {
  PomodoroStateDto currentState = PomodoroStateDto(
    phase: 'OFF',
    cycle: 0,
    totalCycles: 4,
    remainingSeconds: PlatformInt64Util.from(0),
    focusMinutes: 25,
    breakMinutes: 5,
  );
  int? lastStartFocus;
  int? lastStartBreak;
  int? lastStartCycles;
  bool stopCalled = false;
  PomodoroActionResult? stopResult;

  void reset() {
    currentState = PomodoroStateDto(
      phase: 'OFF',
      cycle: 0,
      totalCycles: 4,
      remainingSeconds: PlatformInt64Util.from(0),
      focusMinutes: 25,
      breakMinutes: 5,
    );
    lastStartFocus = null;
    lastStartBreak = null;
    lastStartCycles = null;
    stopCalled = false;
    stopResult = null;
  }

  @override
  Future<PomodoroStateDto> crateApiPomodoroGetPomodoroState() async => currentState;

  @override
  Future<PomodoroActionResult> crateApiPomodoroStartPomodoro({
    required int focusMinutes,
    required int breakMinutes,
    required int cycles,
  }) async {
    lastStartFocus = focusMinutes;
    lastStartBreak = breakMinutes;
    lastStartCycles = cycles;
    currentState = PomodoroStateDto(
      phase: 'FOCUS',
      cycle: 1,
      totalCycles: cycles,
      remainingSeconds: PlatformInt64Util.from(focusMinutes * 60),
      focusMinutes: focusMinutes,
      breakMinutes: breakMinutes,
    );
    return PomodoroActionResult(
      success: true,
      error: '',
      state: currentState,
    );
  }

  @override
  Future<PomodoroActionResult> crateApiPomodoroStopPomodoro() async {
    stopCalled = true;
    if (stopResult != null) {
      return stopResult!;
    }
    currentState = PomodoroStateDto(
      phase: 'OFF',
      cycle: 0,
      totalCycles: 4,
      remainingSeconds: PlatformInt64Util.from(0),
      focusMinutes: 25,
      breakMinutes: 5,
    );
    return PomodoroActionResult(
      success: true,
      error: '',
      state: currentState,
    );
  }
}

void main() {
  final fake = _PomodoroFakeApi();

  setUpAll(() {
    RustLib.initMock(api: fake);
  });

  setUp(() {
    fake.reset();
    appLocale.value = const Locale('pt');
  });

  group('PomodoroCard widget tests', () {
    testWidgets(
      'parado (phase "OFF"): mostra seletores e Iniciar; selecionar 45 min + 2 ciclos chama startPomodoro',
      (tester) async {
        fake.currentState = PomodoroStateDto(
          phase: 'OFF',
          cycle: 0,
          totalCycles: 4,
          remainingSeconds: PlatformInt64Util.from(0),
          focusMinutes: 25,
          breakMinutes: 5,
        );

        await tester.pumpWidget(_wrap(const PomodoroCard()));
        await tester.pump();

        // Verifica que seletores e botão Iniciar estão visíveis
        expect(find.text(tr.pomodoroTitulo), findsOneWidget);
        expect(find.text(tr.pomodoroDescricao), findsOneWidget);
        expect(find.text(tr.pomodoroFoco), findsOneWidget);
        expect(find.text(tr.pomodoroPausa), findsOneWidget);
        expect(find.text(tr.pomodoroCiclos), findsOneWidget);
        expect(find.widgetWithText(FilledButton, tr.pomodoroIniciar), findsOneWidget);

        // Tocar em 45 min e 2 ciclos
        await tester.tap(find.widgetWithText(ChoiceChip, '45 min'));
        await tester.pump();

        await tester.tap(find.widgetWithText(ChoiceChip, '2'));
        await tester.pump();

        // Tocar em Iniciar
        await tester.tap(find.widgetWithText(FilledButton, tr.pomodoroIniciar));
        await tester.pump();
        await tester.pump();

        // Verifica se startPomodoro foi chamado com os argumentos corretos
        expect(fake.lastStartFocus, 45);
        expect(fake.lastStartBreak, 5);
        expect(fake.lastStartCycles, 2);

        // Desmonta widget para cancelar o timer periódico
        await tester.pumpWidget(const SizedBox());
        await tester.pump();
      },
    );

    testWidgets(
      'rodando (phase "FOCUS", 1234 s, ciclo 2/4): mostra "20:34" e "Ciclo 2 de 4"',
      (tester) async {
        fake.currentState = PomodoroStateDto(
          phase: 'FOCUS',
          cycle: 2,
          totalCycles: 4,
          remainingSeconds: PlatformInt64Util.from(1234),
          focusMinutes: 25,
          breakMinutes: 5,
        );

        await tester.pumpWidget(_wrap(const PomodoroCard()));
        await tester.pump();

        // Verifica tempo formatado (1234s = 20:34) e rótulo do ciclo
        expect(find.text('20:34'), findsOneWidget);
        expect(find.text(tr.pomodoroCicloXdeY(2, 4)), findsOneWidget);
        expect(find.text(tr.pomodoroFaseFoco), findsOneWidget);
        expect(find.widgetWithText(OutlinedButton, tr.pomodoroParar), findsOneWidget);

        // Seletores e Iniciar não devem estar visíveis enquanto rodando
        expect(find.text(tr.pomodoroDescricao), findsNothing);
        expect(find.text(tr.pomodoroIniciar), findsNothing);

        await tester.pumpWidget(const SizedBox());
        await tester.pump();
      },
    );

    testWidgets(
      'Parar com fake devolvendo erro "anti_cheat": mostra SnackBar com tr.pomodoroErroAntiBurla e continua rodando',
      (tester) async {
        fake.currentState = PomodoroStateDto(
          phase: 'FOCUS',
          cycle: 2,
          totalCycles: 4,
          remainingSeconds: PlatformInt64Util.from(1234),
          focusMinutes: 25,
          breakMinutes: 5,
        );
        fake.stopResult = PomodoroActionResult(
          success: false,
          error: 'anti_cheat',
          state: PomodoroStateDto(
            phase: 'FOCUS',
            cycle: 2,
            totalCycles: 4,
            remainingSeconds: PlatformInt64Util.from(1234),
            focusMinutes: 25,
            breakMinutes: 5,
          ),
        );

        await tester.pumpWidget(_wrap(const PomodoroCard()));
        await tester.pump();

        // Clica em Parar
        await tester.tap(find.widgetWithText(OutlinedButton, tr.pomodoroParar));
        await tester.pump();
        await tester.pump();

        expect(fake.stopCalled, isTrue);

        // Verifica mensagem de erro no SnackBar
        expect(find.text(tr.pomodoroErroAntiBurla), findsOneWidget);
        expect(find.byType(SnackBar), findsOneWidget);

        // Card continua rodando
        expect(find.text('20:34'), findsOneWidget);
        expect(find.text(tr.pomodoroCicloXdeY(2, 4)), findsOneWidget);
        expect(find.widgetWithText(OutlinedButton, tr.pomodoroParar), findsOneWidget);

        await tester.pumpWidget(const SizedBox());
        await tester.pump();
      },
    );

    testWidgets(
      'Parar com sucesso encerra o pomodoro e volta ao estado desligado',
      (tester) async {
        fake.currentState = PomodoroStateDto(
          phase: 'FOCUS',
          cycle: 1,
          totalCycles: 4,
          remainingSeconds: PlatformInt64Util.from(600),
          focusMinutes: 25,
          breakMinutes: 5,
        );

        await tester.pumpWidget(_wrap(const PomodoroCard()));
        await tester.pump();

        await tester.tap(find.widgetWithText(OutlinedButton, tr.pomodoroParar));
        await tester.pump();
        await tester.pump();

        expect(fake.stopCalled, isTrue);
        expect(find.text(tr.pomodoroParado), findsOneWidget);
        expect(find.widgetWithText(FilledButton, tr.pomodoroIniciar), findsOneWidget);

        await tester.pumpWidget(const SizedBox());
        await tester.pump();
      },
    );

    testWidgets(
      'A-10: PomodoroCard renderiza sem overflow em tela estreita de celular (320px)',
      (tester) async {
        tester.view.physicalSize = const Size(320, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        await tester.pumpWidget(_wrap(const PomodoroCard()));
        await tester.pump();

        expect(tester.takeException(), isNull);
        final titleFinder = find.text(tr.pomodoroTitulo);
        expect(titleFinder, findsOneWidget);
        final textWidget = tester.widget<Text>(titleFinder);
        expect(textWidget.maxLines, 2);

        await tester.pumpWidget(const SizedBox());
        await tester.pump();
      },
    );
  });
}
