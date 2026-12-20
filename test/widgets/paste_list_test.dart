import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Future<void> _pumpDialog(
  WidgetTester tester, {
  bool isWhitelist = false,
}) async {
  tester.view.physicalSize = const Size(1366, 900);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);

  await tester.pumpWidget(
    MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(body: AddBlockDialog(isWhitelist: isWhitelist)),
    ),
  );
  await tester.pumpAndSettle();

  await tester.tap(find.textContaining('Sites e Palavras'));
  await tester.pumpAndSettle();
}

Future<void> _enterAndAdd(WidgetTester tester, String text) async {
  final field = find.byWidgetPredicate(
    (w) =>
        w is TextField &&
        (w.decoration?.hintText?.contains('domínio ou palavra-chave') ?? false),
  );
  expect(field, findsOneWidget);
  await tester.enterText(field, text);
  await tester.pump();
  await tester.tap(find.text('Adicionar'));
  await tester.pump();
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));

  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  testWidgets('1. quebra de linha LF adiciona 3 itens', (tester) async {
    await _pumpDialog(tester);
    await _enterAndAdd(tester, 'a.com\nb.com\nc.com');

    expect(find.widgetWithText(Chip, 'a.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'b.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'c.com'), findsOneWidget);
  });

  testWidgets('2. quebra de linha CRLF do Windows com quebra no fim adiciona 2 itens', (tester) async {
    await _pumpDialog(tester);
    await _enterAndAdd(tester, 'a.com\r\nb.com\r\n');

    expect(find.byType(Chip), findsNWidgets(2));
    expect(find.widgetWithText(Chip, 'a.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'b.com'), findsOneWidget);
  });

  testWidgets('3. separadores virgula e ponto e virgula adicionam 3 itens', (tester) async {
    await _pumpDialog(tester);
    await _enterAndAdd(tester, 'a.com, b.com;c.com');

    expect(find.byType(Chip), findsNWidgets(3));
    expect(find.widgetWithText(Chip, 'a.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'b.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'c.com'), findsOneWidget);
  });

  testWidgets('4. repetidos na lista colada sao ignorados com aviso', (tester) async {
    await _pumpDialog(tester);
    await _enterAndAdd(tester, 'a.com\na.com\nb.com');

    expect(find.byType(Chip), findsNWidgets(2));
    expect(find.widgetWithText(Chip, 'a.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'b.com'), findsOneWidget);
    expect(find.textContaining('2 sites adicionados'), findsOneWidget);
    expect(find.textContaining('1 repetido'), findsOneWidget);
  });

  testWidgets('5. item ja no grupo + novo entra so o novo', (tester) async {
    await _pumpDialog(tester);
    await _enterAndAdd(tester, 'a.com');
    await _enterAndAdd(tester, 'a.com\nb.com');

    expect(find.byType(Chip), findsNWidgets(2));
    expect(find.widgetWithText(Chip, 'a.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'b.com'), findsOneWidget);
    expect(find.textContaining('1 site adicionado'), findsOneWidget);
    expect(find.textContaining('1 repetido'), findsOneWidget);
  });

  testWidgets('6. apenas separadores nao adiciona nada', (tester) async {
    await _pumpDialog(tester);
    await _enterAndAdd(tester, '\n , ;');

    expect(find.byType(Chip), findsNothing);
  });

  testWidgets('7. 500 linhas entram em menos de 1s', (tester) async {
    await _pumpDialog(tester);
    final list500 = List.generate(
      500,
      (i) => 'qa${i.toString().padLeft(3, '0')}-lista.example',
    ).join('\r\n');

    final field = find.byWidgetPredicate(
      (w) =>
          w is TextField &&
          (w.decoration?.hintText?.contains('domínio ou palavra-chave') ?? false),
    );
    await tester.enterText(field, list500);
    await tester.pump();

    final swAdd = Stopwatch()..start();
    await tester.tap(find.text('Adicionar'));
    await tester.pump();
    swAdd.stop();

    expect(find.text('Sites e Palavras-Chave Adicionados (500):'), findsOneWidget);
    expect(find.text('500 sites adicionados'), findsOneWidget);
    expect(find.text('qa000-lista.example'), findsOneWidget);
    expect(swAdd.elapsedMilliseconds, lessThan(1000));
  });

  testWidgets('8. um so item mantem comportamento de regressao', (tester) async {
    await _pumpDialog(tester);
    await _enterAndAdd(tester, 'a.com');
    expect(find.byType(Chip), findsOneWidget);
    expect(find.widgetWithText(Chip, 'a.com'), findsOneWidget);

    await _enterAndAdd(tester, 'a.com');
    expect(find.byType(Chip), findsOneWidget);
    expect(find.textContaining('já foi adicionado ao grupo'), findsOneWidget);
  });

  testWidgets('9. lista branca tem o mesmo comportamento', (tester) async {
    await _pumpDialog(tester, isWhitelist: true);
    await _enterAndAdd(tester, 'a.com\nb.com\nc.com');

    expect(find.byType(Chip), findsNWidgets(3));
    expect(find.widgetWithText(Chip, 'a.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'b.com'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'c.com'), findsOneWidget);
  });
}
