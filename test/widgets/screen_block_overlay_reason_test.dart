import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/screen_block_overlay.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Widget _wrapWithApp(Widget child) {
  return MaterialApp(
    locale: const Locale('pt'),
    supportedLocales: AppLocalizations.supportedLocales,
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
    home: child,
  );
}

void main() {
  late FakeRustLibApi fakeApi;
  late Locale previousLocale;

  setUpAll(() {
    fakeApi = FakeRustLibApi();
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    previousLocale = appLocale.value;
    appLocale.value = const Locale('pt');
  });

  tearDown(() {
    appLocale.value = previousLocale;
  });

  testWidgets('alerta de regra com motivo -> o texto aparece em destaque e em italico entre aspas', (tester) async {
    fakeApi.rules = const [
      RuleItemDto(
        entityId: 'steam',
        displayName: 'Steam',
        dailyQuotaSeconds: 0,
        isBlockedCompletely: true,
        mode: 'block',
        updatedAtUtc: 1700000000,
        targetType: 'app',
        pattern: 'steam',
        reason: 'Foco total no TCC',
        breathSeconds: 0,
      ),
    ];

    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          onCoverScreen: () async {},
          onDismissScreen: () async {},
          isWindowVisible: () async => true,
          closeWindow: (_) async {},
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    current = ScreenAlertDto(
      seq: 1,
      atMs: DateTime.now().millisecondsSinceEpoch,
      kind: 'app',
      name: 'steam',
      reason: 'quota',
      address: '',
      entityId: 'steam',
      breathSeconds: 0,
    );

    await tester.pump(const Duration(seconds: 1));
    await tester.pump();

    final reasonFinder = find.byKey(const ValueKey('screen_block_rule_reason'));
    expect(reasonFinder, findsOneWidget);
    expect(find.text('“Foco total no TCC”'), findsOneWidget);

    final textWidget = tester.widget<Text>(find.text('“Foco total no TCC”'));
    expect(textWidget.style?.fontStyle, FontStyle.italic);
  });

  testWidgets('alerta de regra sem motivo -> nada muda, motivo nao aparece', (tester) async {
    fakeApi.rules = const [
      RuleItemDto(
        entityId: 'steam',
        displayName: 'Steam',
        dailyQuotaSeconds: 0,
        isBlockedCompletely: true,
        mode: 'block',
        updatedAtUtc: 1700000000,
        targetType: 'app',
        pattern: 'steam',
        reason: null,
        breathSeconds: 0,
      ),
    ];

    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          onCoverScreen: () async {},
          onDismissScreen: () async {},
          isWindowVisible: () async => true,
          closeWindow: (_) async {},
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    current = ScreenAlertDto(
      seq: 1,
      atMs: DateTime.now().millisecondsSinceEpoch,
      kind: 'app',
      name: 'steam',
      reason: 'quota',
      address: '',
      entityId: 'steam',
      breathSeconds: 0,
    );

    await tester.pump(const Duration(seconds: 1));
    await tester.pump();

    expect(find.byKey(const ValueKey('screen_block_rule_reason')), findsNothing);
    expect(find.textContaining('Foco total no TCC'), findsNothing);
  });

  testWidgets('alerta para app sem regra correspondente -> nada muda, motivo nao aparece', (tester) async {
    fakeApi.rules = const [
      RuleItemDto(
        entityId: 'steam',
        displayName: 'Steam',
        dailyQuotaSeconds: 0,
        isBlockedCompletely: true,
        mode: 'block',
        updatedAtUtc: 1700000000,
        targetType: 'app',
        pattern: 'steam',
        reason: 'Foco total',
        breathSeconds: 0,
      ),
    ];

    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          onCoverScreen: () async {},
          onDismissScreen: () async {},
          isWindowVisible: () async => true,
          closeWindow: (_) async {},
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    current = ScreenAlertDto(
      seq: 1,
      atMs: DateTime.now().millisecondsSinceEpoch,
      kind: 'app',
      name: 'discord',
      reason: 'quota',
      address: '',
      entityId: 'discord',
      breathSeconds: 0,
    );

    await tester.pump(const Duration(seconds: 1));
    await tester.pump();

    expect(find.byKey(const ValueKey('screen_block_rule_reason')), findsNothing);
  });

  testWidgets('alerta site adult mostra motivoAdulto e nao motivoQuota', (tester) async {
    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          onCoverScreen: () async {},
          onDismissScreen: () async {},
          isWindowVisible: () async => true,
          closeWindow: (_) async {},
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    current = ScreenAlertDto(
      seq: 1,
      atMs: DateTime.now().millisecondsSinceEpoch,
      kind: 'site',
      name: 'sexogsamfunn.no',
      reason: 'adult',
      address: '',
      entityId: 'adult_filter',
      breathSeconds: 0,
    );

    await tester.pump(const Duration(seconds: 1));
    await tester.pump();

    expect(find.textContaining('Conteúdo adulto fica bloqueado o tempo todo.'), findsOneWidget);
    expect(find.textContaining('O limite de tempo de hoje acabou.'), findsNothing);
  });

  testWidgets('regressao: alerta quota continua mostrando motivoQuota', (tester) async {
    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          onCoverScreen: () async {},
          onDismissScreen: () async {},
          isWindowVisible: () async => true,
          closeWindow: (_) async {},
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    current = ScreenAlertDto(
      seq: 1,
      atMs: DateTime.now().millisecondsSinceEpoch,
      kind: 'app',
      name: 'discord',
      reason: 'quota',
      address: '',
      entityId: 'discord',
      breathSeconds: 0,
    );

    await tester.pump(const Duration(seconds: 1));
    await tester.pump();

    expect(find.textContaining('O limite de tempo de hoje acabou.'), findsOneWidget);
  });
}
