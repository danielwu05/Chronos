import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:chronos_app/main.dart';
import 'test_helper.dart';

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    await initQaTestEnvironment(onboarded: true);
  });

  testWidgets('Home: exibe tela principal com dashboard e navegação', (WidgetTester tester) async {
    await pumpChronosApp(tester);

    expect(find.byType(ChronosApp), findsOneWidget);
    expect(find.byType(HomeScreen), findsOneWidget);

    await takeQaScreenshot(binding, 'home_screen', tester);
  });

  testWidgets('Home: fluxo real via UI - alternar abas de navegação principal', (WidgetTester tester) async {
    await pumpChronosApp(tester);

    // Começa na aba 0 (Dashboard)
    expect(homeTabNotifier.value, equals(0));

    // Alterna para a aba de Regras (aba 2)
    await switchToTab(tester, 2);
    expect(homeTabNotifier.value, equals(2));

    // Retorna para o Dashboard (aba 0)
    await switchToTab(tester, 0);
    expect(homeTabNotifier.value, equals(0));
    expect(find.byType(HomeScreen), findsOneWidget);
  });
}
