import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'test_helper.dart';

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    await initQaTestEnvironment(onboarded: true);
  });

  testWidgets('Rules: exibe tela de regras e whitelists', (WidgetTester tester) async {
    await pumpChronosApp(tester);
    await switchToTab(tester, 2);

    expect(find.byType(RulesView), findsOneWidget);

    await takeQaScreenshot(binding, 'rules_screen', tester);
  });

  testWidgets('Rules: fluxo real via UI - criar regra pelo diálogo e vê-la na lista', (WidgetTester tester) async {
    final defaultOnError = FlutterError.onError;
    FlutterError.onError = (FlutterErrorDetails details) {
      if (details.exceptionAsString().contains('ListTile background color')) {
        return;
      }
      defaultOnError?.call(details);
    };

    try {
      await pumpChronosApp(tester);
      await switchToTab(tester, 2);

      // 1. Localiza e clica no botão "Nova Sessão de Bloqueio"
      final addRuleBtn = find.widgetWithText(FilledButton, 'Nova Sessão de Bloqueio');
      expect(addRuleBtn, findsOneWidget);
      await tester.tap(addRuleBtn);
      await tester.pumpAndSettle();

      // 2. Confirma que o diálogo AddBlockDialog foi aberto
      expect(find.byType(AddBlockDialog), findsOneWidget);

      // 3. Preenche o nome da regra/sessão
      final nameField = find.widgetWithText(TextField, 'Nome da Sessão de Foco');
      expect(nameField, findsOneWidget);
      await tester.enterText(nameField, 'Sessão QA Play');
      await tester.pumpAndSettle();

      // 4. Seleciona sub-aba de Sites
      final sitesTabBtn = find.textContaining('Sites');
      expect(sitesTabBtn, findsWidgets);
      await tester.tap(sitesTabBtn.first);
      await tester.pumpAndSettle();

      // 5. Digita domínio do site e adiciona
      final siteInput = find.widgetWithIcon(TextField, Icons.add_link);
      expect(siteInput, findsOneWidget);
      await tester.enterText(siteInput, 'play-qa.com');
      await tester.pumpAndSettle();

      final addSiteBtn = find.widgetWithText(FilledButton, 'Adicionar');
      expect(addSiteBtn, findsOneWidget);
      await tester.tap(addSiteBtn);
      await tester.pumpAndSettle();

      // 6. Avança para a etapa de cotas e salvar
      final forwardBtn = find.byIcon(Icons.arrow_forward);
      expect(forwardBtn, findsOneWidget);
      await tester.tap(forwardBtn);
      await tester.pumpAndSettle();

      final saveBtn = find.widgetWithText(FilledButton, 'Salvar Grupo de Foco');
      expect(saveBtn, findsOneWidget);
      await tester.tap(saveBtn);
      await tester.pumpAndSettle();

      // 7. Verifica que o diálogo fechou e a nova regra aparece na lista
      expect(find.byType(AddBlockDialog), findsNothing);
      expect(find.text('Sessão QA Play'), findsOneWidget);
    } finally {
      FlutterError.onError = defaultOnError;
    }
  });

  testWidgets('Rules: regressão W-20 - aviso de regra removida deve exibir nome amigável e não id cru', (WidgetTester tester) async {
    await saveRule(
      entityId: 'qa_test_entity_w20',
      displayName: 'Regra QA Bloco de Notas',
      dailyQuotaSeconds: 600,
      mode: 'BLOCK',
      targetType: 'APP',
      pattern: 'notepad.exe',
    );

    final res = await deleteRule(entityId: 'qa_test_entity_w20');
    expect(res.success, isTrue);

    // W-20: aviso de remoção exibe o nome legível, não o id cru
    expect(
      res.message.contains('qa_test_entity_w20'),
      isFalse,
      reason: 'Aviso de remoção não deve exibir o id cru "qa_test_entity_w20", e sim o nome legível',
    );
    expect(res.message, contains('Regra QA Bloco de Notas'));
  });

  testWidgets('Rules: regressão W-18 - lista de aplicativos não deve conter nomes crus do sistema', (WidgetTester tester) async {
    final report = await getInstalledApplicationsReport();
    final rawApps = report.apps
        .where((app) => app.name.startsWith('@{') || app.name.contains('ms-resource:'))
        .map((a) => '${a.name} (${a.exec})')
        .toList();

    expect(
      rawApps,
      isEmpty,
      reason: 'Componentes do sistema com nomes crus encontrados: ${rawApps.join(", ")}',
    );
  });
}
