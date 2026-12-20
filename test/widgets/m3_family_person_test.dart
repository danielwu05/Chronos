// MULTI M3-3 — tela Pessoa (spec docs/superpowers/specs/2026-12-16-multi-m3-familia.md).
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/people.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/family_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

PlatformInt64 _i(int v) => PlatformInt64Util.from(v);
int _nowSecs() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

FamilyPersonDeviceDto _dev(String id, String name,
        {String kind = 'phone', bool disconnected = false, int today = 0, int? seen}) =>
    FamilyPersonDeviceDto(
      deviceId: id,
      name: name,
      platform: 'android',
      kind: kind,
      lastSeenUtc: _i(seen ?? _nowSecs()),
      disconnected: disconnected,
      todaySeconds: _i(today),
    );

class _M33FakeApi extends FakeRustLibApi {
  late FamilyPeopleDto people;
  final calls = <String>[];
  Map<String, List<InstalledAppDto>> apps = {};

  void reset() {
    calls.clear();
    apps = {};
    rules = const [
      RuleItemDto(
        entityId: 'redes',
        displayName: 'Redes sociais',
        dailyQuotaSeconds: 3600,
        isBlockedCompletely: false,
        mode: 'PARENTAL',
        ratchetLockedUntilUtc: null,
        updatedAtUtc: 1795800000,
        targetType: 'SITE',
        pattern: 'instagram.com',
        weekendQuotaSeconds: null,
        scheduleJson: null,
        breathSeconds: 0,
      ),
    ];
    people = FamilyPeopleDto(
      people: [
        FamilyPersonDto(
          personId: 'p1',
          name: 'Pedro',
          role: 'DEPENDENTE',
          colorBg: '#2a2140',
          colorFg: '#c4b5fd',
          devices: [
            _dev('DEV-PC', 'PC do Pedro', kind: 'desktop', today: 3300),
            _dev('DEV-CEL', 'Celular do Pedro', today: 2400, seen: _nowSecs() - 5 * 3600),
          ],
          todaySeconds: _i(5700),
          rules: [
            FamilyPersonRuleDto(
              entityId: 'redes',
              displayName: 'Redes sociais',
              dailyQuotaSeconds: _i(3600),
              isBlockedCompletely: false,
              consumedTodaySeconds: _i(2880),
              onDeviceIds: const ['DEV-PC', 'DEV-CEL'],
              createdBy: 'você',
            ),
          ],
        ),
        FamilyPersonDto(
          personId: 'p2',
          name: 'Laura',
          role: 'DEPENDENTE',
          colorBg: '#3a2a14',
          colorFg: '#f0b44c',
          devices: const [],
          todaySeconds: _i(0),
          rules: const [],
        ),
      ],
      unassigned: const [], guardians: const [],
      error: null,
    );
  }

  @override
  Future<FamilyPeopleDto> crateApiPeopleGetFamilyPeople() async => people;
  @override
  Future<List<ParentalAlertDto>> crateApiSyncGetParentalAlerts({required int limit}) async => const [];
  @override
  Future<void> crateApiSyncMarkParentalAlertsSeen() async {}
  @override
  Future<List<MyDeviceDto>> crateApiSyncGetMyDevices() async => const [];
  @override
  Future<List<InstalledAppDto>> crateApiSyncGetChildInstalledApps({required String deviceId}) async {
    calls.add('apps:$deviceId');
    return apps[deviceId] ?? const [];
  }

  @override
  Future<ActionFeedback> crateApiPeopleRenameFamilyPerson({required String personId, required String name}) async {
    calls.add('rename:$personId:$name');
    return const ActionFeedback(success: true, message: 'Nome atualizado.');
  }

  @override
  Future<ActionFeedback> crateApiPeopleDeleteFamilyPerson({required String personId}) async {
    calls.add('delete:$personId');
    people = FamilyPeopleDto(
      people: people.people.where((p) => p.personId != personId).toList(),
      unassigned: people.unassigned,
      guardians: const [],
      error: null,
    );
    return const ActionFeedback(success: true, message: 'Pessoa removida.');
  }

  @override
  Future<ActionFeedback> crateApiPeopleAssignDeviceToPerson({required String deviceId, required String personId}) async {
    calls.add('assign:$deviceId>$personId');
    return const ActionFeedback(success: true, message: 'Aparelho movido.');
  }

  @override
  Future<ActionFeedback> crateApiSyncLabelDevice({required String deviceId, String? name, String? kind}) async {
    calls.add('label:$deviceId:$name');
    return const ActionFeedback(success: true, message: 'Aparelho atualizado.');
  }
}

Widget _wrap(Widget child) => MaterialApp(
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: Scaffold(body: child),
    );

void main() {
  late _M33FakeApi api;
  setUpAll(() {
    api = _M33FakeApi();
    RustLib.initMock(api: api);
  });
  setUp(() => api.reset());

  Future<void> openPedro(WidgetTester tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 1400));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(_wrap(const FamilyView()));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_person_card_p1')));
    await tester.pumpAndSettle();
  }

  testWidgets('M3-3: tocar no cartão abre a Pessoa com aparelhos e regras; voltar volta para a Família', (tester) async {
    await openPedro(tester);
    expect(find.byKey(const Key('family_person_view_p1')), findsOneWidget);
    expect(find.text('Pedro'), findsOneWidget);
    expect(find.text('${tr.papelDependente} · ${tr.pessoaResumo(2, '1h 35min')}'), findsOneWidget);
    expect(find.text(tr.adicionarAparelhoDe('Pedro')), findsOneWidget);
    expect(find.text(tr.novaRegraPara('Pedro')), findsOneWidget);
    // aparelhos: nome, tipo · plataforma · estado, hoje
    expect(find.byKey(const Key('family_device_row_DEV-PC')), findsOneWidget);
    expect(find.text('PC do Pedro'), findsWidgets);
    expect(find.textContaining(tr.onlineAgora), findsOneWidget);
    expect(find.textContaining(tr.vistoHa('5 h')), findsOneWidget);
    expect(find.text(tr.hojeUso('55min')), findsOneWidget);
    // regras: nome, criada por, uso, chips dos aparelhos
    expect(find.text(tr.regrasDe('Pedro')), findsOneWidget);
    expect(find.byKey(const Key('family_person_rule_redes')), findsOneWidget);
    expect(find.text(tr.criadaPor('você')), findsOneWidget);
    expect(find.text('48min / 1h 00min'), findsOneWidget);
    expect(find.byKey(const Key('family_rule_chip_redes_DEV-PC')), findsOneWidget);
    expect(find.byKey(const Key('family_rule_chip_redes_DEV-CEL')), findsOneWidget);

    await tester.tap(find.byKey(const Key('family_person_back_btn')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_person_view_p1')), findsNothing);
    expect(find.byKey(const Key('family_person_card_p1')), findsOneWidget);
  });

  testWidgets('M3-3: renomear a pessoa e um aparelho', (tester) async {
    await openPedro(tester);
    await tester.tap(find.byKey(const Key('family_person_rename_btn')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('family_person_name_field')), 'Pedrinho');
    await tester.tap(find.byKey(const Key('family_person_save_btn')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('rename:p1:Pedrinho'));

    await tester.tap(find.byKey(const Key('family_device_rename_DEV-PC')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('family_device_name_field')), 'PC novo');
    await tester.tap(find.byKey(const Key('family_device_name_save')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('label:DEV-PC:PC novo'));
  });

  testWidgets('M3-3: mover aparelho para "Sem pessoa" e para outra pessoa', (tester) async {
    await openPedro(tester);
    await tester.tap(find.byKey(const Key('family_device_menu_DEV-CEL')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_move_DEV-CEL_none')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('assign:DEV-CEL>'));
    await tester.tap(find.byKey(const Key('family_device_menu_DEV-PC')));
    await tester.pumpAndSettle();
    // a própria pessoa não aparece como destino
    expect(find.byKey(const Key('family_move_DEV-PC_p1')), findsNothing);
    await tester.tap(find.byKey(const Key('family_move_DEV-PC_p2')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('assign:DEV-PC>p2'));
  });

  testWidgets('M3-3: excluir a pessoa pede confirmação e volta para a Família', (tester) async {
    await openPedro(tester);
    await tester.tap(find.byKey(const Key('family_person_menu')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_person_delete')));
    await tester.pumpAndSettle();
    expect(find.text(tr.excluirPessoaConfirmar('Pedro')), findsOneWidget);
    await tester.tap(find.byKey(const Key('family_person_delete_confirm')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('delete:p1'));
    expect(find.byKey(const Key('family_person_view_p1')), findsNothing);
    expect(find.byKey(const Key('family_person_card_p1')), findsNothing);
  });

  testWidgets('M3-3: "Nova regra" lista os apps do aparelho da pessoa; sem aparelho ativo fica desligado', (tester) async {
    api.apps = {
      'DEV-PC': const [InstalledAppDto(id: 'jogo', name: 'Jogo do Pedro', exec: 'jogo', iconName: '', iconPath: '')],
    };
    await openPedro(tester);
    await tester.tap(find.byKey(const Key('family_person_new_rule_btn')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('apps:DEV-PC'));
    expect(find.text('Jogo do Pedro'), findsOneWidget);
    await tester.tapAt(const Offset(5, 5));
    await tester.pumpAndSettle();

    // Laura: sem aparelho → botão desligado e aviso
    await tester.tap(find.byKey(const Key('family_person_back_btn')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_person_card_p2')));
    await tester.pumpAndSettle();
    final btn = tester.widget<FilledButton>(find.byKey(const Key('family_person_new_rule_btn')));
    expect(btn.onPressed, isNull);
    expect(find.text(tr.nenhumAparelhoDaPessoa), findsOneWidget);
    expect(find.text(tr.nenhumaRegraDaPessoa('Laura')), findsOneWidget);
  });

  testWidgets('M3-3: largura de celular (360) sem estouro', (tester) async {
    await tester.binding.setSurfaceSize(const Size(360, 1600));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(_wrap(const FamilyView()));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_person_card_p1')));
    await tester.pumpAndSettle();
    // 1 coluna: aparelhos em cima, regras embaixo, cada um com a largura toda
    final row = tester.getRect(find.byKey(const Key('family_device_row_DEV-PC')));
    final rule = tester.getRect(find.byKey(const Key('family_person_rule_redes')));
    expect(rule.top, greaterThan(row.bottom));
    expect(row.width, greaterThan(250));
    expect(tester.takeException(), isNull);
    expect(find.byKey(const Key('family_person_view_p1')), findsOneWidget);
  });
}
