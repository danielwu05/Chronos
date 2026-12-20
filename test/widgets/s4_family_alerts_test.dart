import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/family_alerts_section.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Widget _wrap(Widget child) => MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: Scaffold(body: SingleChildScrollView(child: child)),
    );

ParentalAlertDto _alert(String kind, String title, {bool unread = true, int at = 1795990000}) =>
    ParentalAlertDto(
      deviceId: 'DEV-CHILD',
      deviceName: 'Tablet',
      atUtc: PlatformInt64Util.from(at),
      receivedAtUtc: PlatformInt64Util.from(at),
      kind: kind,
      title: title,
      detail: 'detalhe $kind',
      unread: unread,
    );

void main() {
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));
  setUp(() => appLocale.value = const Locale('pt'));

  testWidgets('sem alertas mostra o texto vazio', (tester) async {
    await tester.pumpWidget(_wrap(FamilyAlertsSection(loadOverride: () async => const [])));
    await tester.pumpAndSettle();
    expect(find.text('Alertas'), findsOneWidget);
    expect(find.textContaining('Nenhum alerta'), findsOneWidget);
    expect(find.byKey(const Key('family_alerts_mark_seen')), findsNothing);
  });

  testWidgets('alertas novos: contador, lista e marcar como vistos', (tester) async {
    var alerts = [
      _alert('service_stopped', 'Chronos parado'),
      _alert('guardian_password_failed', 'Senha do responsável errada'),
      _alert('no_signal', 'Sem sinal', unread: false),
    ];
    var marked = 0;
    await tester.pumpWidget(_wrap(FamilyAlertsSection(
      loadOverride: () async => alerts,
      markSeenOverride: () async {
        marked++;
        alerts = [for (final a in alerts) _alert(a.kind, a.title, unread: false)];
      },
    )));
    await tester.pumpAndSettle();
    expect(find.text('Alertas · 2 novos'), findsOneWidget);
    expect(find.text('Tablet · Chronos parado'), findsOneWidget);
    expect(find.text('detalhe no_signal'), findsOneWidget);

    await tester.tap(find.byKey(const Key('family_alerts_mark_seen')));
    await tester.pumpAndSettle();
    expect(marked, 1);
    expect(find.text('Alertas'), findsOneWidget);
    expect(find.byKey(const Key('family_alerts_mark_seen')), findsNothing);
  });

  testWidgets('mais de 5 alertas: mostrar todos / menos', (tester) async {
    final alerts = [for (var i = 0; i < 7; i++) _alert('unlock_failed', 'Tentativa $i', unread: false)];
    await tester.pumpWidget(_wrap(FamilyAlertsSection(loadOverride: () async => alerts)));
    await tester.pumpAndSettle();
    expect(find.textContaining('Tentativa'), findsNWidgets(5));
    await tester.tap(find.text('Mostrar todos'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Tentativa'), findsNWidgets(7));
  });

  testWidgets('relatório semanal carrega ao abrir e mostra os números', (tester) async {
    var loads = 0;
    final report = ChildWeeklyReportDto(
      deviceId: 'DEV-CHILD',
      deviceName: 'Tablet',
      periodStartUtc: PlatformInt64Util.from(0),
      periodEndUtc: PlatformInt64Util.from(0),
      totalSeconds: PlatformInt64Util.from(9000),
      rules: [
        RuleWeekUsageDto(
          entityId: 'games',
          displayName: 'Jogos',
          seconds: PlatformInt64Util.from(9000),
          dailyQuotaSeconds: PlatformInt64Util.from(3600),
        ),
      ],
      attempts: PlatformInt64Util.from(4),
      alerts: PlatformInt64Util.from(1),
      rulesChanged: PlatformInt64Util.from(2),
      daysWithinQuota: PlatformInt64Util.from(6),
      streakDays: PlatformInt64Util.from(0),
    );
    await tester.pumpWidget(_wrap(ChildWeeklyReportTile(
      deviceId: 'DEV-CHILD',
      loadOverride: (_) async {
        loads++;
        return report;
      },
    )));
    expect(loads, 0, reason: 'só carrega ao abrir');
    await tester.tap(find.text('Relatório dos últimos 7 dias'));
    await tester.pumpAndSettle();
    expect(loads, 1);
    expect(find.text('Uso total: 2h 30min'), findsOneWidget);
    expect(find.text('Tentativas bloqueadas: 4'), findsOneWidget);
    expect(find.text('Dias dentro da cota: 6/7'), findsOneWidget);
    expect(find.text('Jogos'), findsOneWidget);
  });
}
