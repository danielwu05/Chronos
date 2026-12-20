import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'test_helper.dart';

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    await initQaTestEnvironment(onboarded: true);
  });

  testWidgets('Settings: exibe tela de configurações gerais e estilo', (WidgetTester tester) async {
    await pumpChronosApp(tester);
    await switchToTab(tester, 3);

    expect(find.byType(GeneralSettingsView), findsOneWidget);

    await takeQaScreenshot(binding, 'settings_screen', tester);
  });

  testWidgets('Settings: fluxo real via UI - alterar opção de Pílula e conferir persistência no Rust', (WidgetTester tester) async {
    await pumpChronosApp(tester);
    await switchToTab(tester, 3);

    expect(find.byType(GeneralSettingsView), findsOneWidget);

    // 1. Obtém o estado inicial direto da API Rust
    final initialPill = getDesktopPillEnabled();

    // 2. Localiza e rola até o switch da Pílula (Android ou Desktop)
    Finder tileFinder;
    if (Platform.isAndroid) {
      tileFinder = find.byKey(const Key('android_pill_enabled_switch'));
    } else {
      tileFinder = find.widgetWithText(SwitchListTile, 'Pílula do Chronos na tela');
    }
    await tester.scrollUntilVisible(tileFinder.first, 200.0, scrollable: find.byType(Scrollable).first);
    expect(tileFinder.first, findsOneWidget);

    final switchFinder = find.descendant(of: tileFinder.first, matching: find.byType(Switch));

    // 3. Toca no Switch para alternar o valor
    await tester.tap(switchFinder.first);
    await tester.pumpAndSettle();

    // 4. Confere a persistência do novo valor lendo de volta do Rust
    final updatedPill = getDesktopPillEnabled();
    expect(
      updatedPill,
      equals(!initialPill),
      reason: 'O valor da opção de pílula alterado pela UI deve persistir e ser refletido pelo Rust',
    );

    // 5. Restaura o estado anterior via UI
    await tester.tap(switchFinder.first);
    await tester.pumpAndSettle();
    expect(getDesktopPillEnabled(), equals(initialPill));
  });
}
