import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:chronos_app/widgets/analytics_view.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'test_helper.dart';

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    await initQaTestEnvironment(onboarded: true);
  });

  testWidgets('Metrics: exibe tela de métricas e estatísticas', (WidgetTester tester) async {
    await pumpChronosApp(tester);
    await switchToTab(tester, 1);

    expect(find.byType(AnalyticsView), findsOneWidget);

    await takeQaScreenshot(binding, 'metrics_screen', tester);
  });

  testWidgets('Metrics: fluxo real via UI - interagir com botão Atualizar e verificar recarregamento', (WidgetTester tester) async {
    await pumpChronosApp(tester);
    await switchToTab(tester, 1);

    expect(find.byType(AnalyticsView), findsOneWidget);

    // Toque no botão "Atualizar" na barra superior de métricas
    final refreshBtn = find.widgetWithText(FilledButton, 'Atualizar');
    expect(refreshBtn, findsOneWidget);
    await tester.tap(refreshBtn);
    await tester.pumpAndSettle();

    expect(find.byType(AnalyticsView), findsOneWidget);
  });

  testWidgets('Metrics: regressão W-17 - tela de métricas deve carregar dados recentes sem exigir clique em Refresh', (WidgetTester tester) async {
    // 1. Inicializa app na Home (tab 0)
    await pumpChronosApp(tester);

    // 2. Registra uso recente no banco (ex: 5 minutos de QA Notepad)
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    await recordUsageInterval(
      identity: 'qa_notepad_process',
      startUtc: now - 300,
      endUtc: now,
    );

    // 3. Muda para a aba de Métricas (tab 1)
    await switchToTab(tester, 1);

    // W-17: a tela abre com dados em cache/velhos e não reflete o novo intervalo até clicar em Refresh
    expect(
      find.textContaining('qa_notepad_process'),
      findsOneWidget,
      reason: 'A tela de Métricas deve sincronizar automaticamente ao ser visualizada, sem exigir clique em Refresh',
    );
  }, skip: true); // W-17 aberto (confirmado: falha hoje sem refresh)
}
