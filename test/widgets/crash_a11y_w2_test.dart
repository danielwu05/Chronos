// CRASH-A11Y-W2 (Claude 18/12): no Windows `accessibleNavigation` NUNCA fica verdadeiro (provado na VM: nem com o Narrador ligado
// antes de abrir o app), mas a semântica liga com o Narrador OU com qualquer cliente UI Automation. O contorno de 03/12 (sem tooltips)
// olhava só `accessibleNavigation` → nunca valia no W. Agora: no Windows, semântica ligada = sem tooltips (o nome fica pela Semantics).
// Linux/Android: igual a antes (só `accessibleNavigation`).
import 'package:chronos_app/main.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _app() => MaterialApp(
      builder: buildChronosAppContent,
      home: Scaffold(
        body: Column(children: [
          A11ySafeTooltip(message: 'Dica A', child: IconButton(icon: const Icon(Icons.close), onPressed: () {})),
          IconButton(tooltip: 'Dica B', icon: const Icon(Icons.info), onPressed: () {}),
        ]),
      ),
    );

bool _hidden() => find.byWidgetPredicate((w) => w is TooltipVisibility && !w.visible).evaluate().isNotEmpty;

void main() {
  tearDown(() => debugA11yIsWindowsOverride = null);

  testWidgets('W + semântica ligada (UIA/Narrador) sem accessibleNavigation → sem tooltips, nome pela Semantics', (tester) async {
    debugA11yIsWindowsOverride = true;
    final sem = tester.ensureSemantics();
    await tester.pumpWidget(_app());
    expect(_hidden(), isTrue);
    expect(find.byType(Tooltip).evaluate().where((e) => (e.widget as Tooltip).message == 'Dica A'), isEmpty);
    expect(find.bySemanticsLabel('Dica A'), findsOneWidget);
    sem.dispose();
  });

  testWidgets('W + semântica desligada → tooltips normais', (tester) async {
    debugA11yIsWindowsOverride = true;
    await tester.pumpWidget(_app());
    expect(_hidden(), isFalse);
    expect(find.byWidgetPredicate((w) => w is Tooltip && w.message == 'Dica A'), findsOneWidget);
  }, semanticsEnabled: false);

  testWidgets('Linux + semântica ligada sem accessibleNavigation → tooltips normais (sem regressão)', (tester) async {
    debugA11yIsWindowsOverride = false;
    final sem = tester.ensureSemantics();
    await tester.pumpWidget(_app());
    expect(_hidden(), isFalse);
    expect(find.byWidgetPredicate((w) => w is Tooltip && w.message == 'Dica A'), findsOneWidget);
    sem.dispose();
  });

  testWidgets('W: semântica liga DEPOIS de aberto → some o tooltip; desliga → volta', (tester) async {
    debugA11yIsWindowsOverride = true;
    await tester.pumpWidget(_app());
    expect(_hidden(), isFalse);
    final sem = tester.ensureSemantics();
    await tester.pump();
    expect(_hidden(), isTrue);
    expect(find.byWidgetPredicate((w) => w is Tooltip && w.message == 'Dica A'), findsNothing);
    sem.dispose();
    await tester.pump();
    expect(_hidden(), isFalse);
    expect(find.byWidgetPredicate((w) => w is Tooltip && w.message == 'Dica A'), findsOneWidget);
  }, semanticsEnabled: false);

  testWidgets('accessibleNavigation verdadeiro continua valendo em qualquer plataforma', (tester) async {
    debugA11yIsWindowsOverride = false;
    await tester.pumpWidget(MediaQuery(data: const MediaQueryData(accessibleNavigation: true), child: _app()));
    expect(_hidden(), isTrue);
  });
}
