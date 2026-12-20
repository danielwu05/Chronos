// MULTI M3-2 — tela Família por pessoas (spec docs/superpowers/specs/2026-12-16-multi-m3-familia.md).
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

FamilyPersonDeviceDto _dev(String id, String name, {String kind = 'phone', bool disconnected = false, int today = 0}) =>
    FamilyPersonDeviceDto(
      deviceId: id,
      name: name,
      platform: 'android',
      kind: kind,
      lastSeenUtc: _i(1795800000),
      disconnected: disconnected,
      todaySeconds: _i(today),
    );

FamilyPersonRuleDto _rule(String id, String name, int used, int quota, List<String> on) => FamilyPersonRuleDto(
      entityId: id,
      displayName: name,
      dailyQuotaSeconds: _i(quota),
      isBlockedCompletely: false,
      consumedTodaySeconds: _i(used),
      onDeviceIds: on,
      createdBy: 'você',
    );

FamilyPersonDto _person(String id, String name, List<FamilyPersonDeviceDto> devices,
        {List<FamilyPersonRuleDto> rules = const [], int today = 0}) =>
    FamilyPersonDto(
      personId: id,
      name: name,
      role: 'DEPENDENTE',
      colorBg: '#2a2140',
      colorFg: '#c4b5fd',
      devices: devices,
      todaySeconds: _i(today),
      rules: rules,
    );

ParentalAlertDto _alert(String deviceId, {bool unread = true}) => ParentalAlertDto(
      deviceId: deviceId,
      deviceName: 'x',
      atUtc: _i(1795800000),
      receivedAtUtc: _i(1795800000),
      kind: 'wrong_guardian_password',
      title: 'Senha do responsável digitada errada',
      detail: '',
      unread: unread,
    );

class _M3FakeApi extends FakeRustLibApi {
  FamilyPeopleDto people = const FamilyPeopleDto(people: [], unassigned: [], guardians: [], error: null);
  List<ParentalAlertDto> alerts = const [];
  final created = <String>[];
  final assigned = <String>[];
  final deletedDevices = <String>[];
  String createError = '';
  bool canLeave = false;
  ActionFeedback leaveResult = const ActionFeedback(success: true, message: 'Você saiu da família.');
  int leaveCalls = 0;

  @override
  Future<FamilyPeopleDto> crateApiPeopleGetFamilyPeople() async => people;

  @override
  Future<bool> crateApiPeopleCanLeaveFamily() async => canLeave;

  @override
  Future<ActionFeedback> crateApiPeopleLeaveFamilyAsGuardian() async {
    leaveCalls++;
    return leaveResult;
  }

  @override
  Future<List<ParentalAlertDto>> crateApiSyncGetParentalAlerts({required int limit}) async => alerts;

  @override
  Future<void> crateApiSyncMarkParentalAlertsSeen() async {}

  @override
  Future<List<MyDeviceDto>> crateApiSyncGetMyDevices() async => [
        MyDeviceDto(
          deviceId: 'DEV-PAI',
          name: 'PC do escritório',
          kind: 'desktop',
          platform: 'linux',
          isThis: true,
          lastSeenUtc: _i(1795800000),
          online: true,
          todaySeconds: _i(0),
          appVersion: '',
          needsUpdate: false,
        ),
      ];

  @override
  Future<CreatePersonResultDto> crateApiPeopleCreateFamilyPerson({required String name, required String role}) async {
    if (createError.isNotEmpty) {
      return CreatePersonResultDto(success: false, message: createError, personId: '');
    }
    created.add('$name|$role');
    return CreatePersonResultDto(success: true, message: 'Pessoa criada.', personId: 'person-new');
  }

  @override
  Future<ActionFeedback> crateApiPeopleAssignDeviceToPerson({required String deviceId, required String personId}) async {
    assigned.add('$deviceId>$personId');
    return const ActionFeedback(success: true, message: 'Aparelho movido.');
  }

  @override
  Future<ActionFeedback> crateApiPeopleDeleteDisconnectedDevice({required String deviceId}) async {
    deletedDevices.add(deviceId);
    return const ActionFeedback(success: true, message: 'Aparelho excluído.');
  }
}

Widget _wrap(Widget child, {double width = 1280}) => MaterialApp(
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: MediaQuery(
        data: MediaQueryData(size: Size(width, 900)),
        child: Scaffold(body: SizedBox(width: width, child: child)),
      ),
    );

void main() {
  late _M3FakeApi api;
  setUpAll(() {
    api = _M3FakeApi();
    RustLib.initMock(api: api);
  });
  setUp(() {
    api.people = const FamilyPeopleDto(people: [], unassigned: [], guardians: [], error: null);
    api.alerts = const [];
    api.created.clear();
    api.assigned.clear();
    api.deletedDevices.clear();
    api.createError = '';
    api.canLeave = false;
    api.leaveResult = const ActionFeedback(success: true, message: 'Você saiu da família.');
    api.leaveCalls = 0;
  });

  Future<void> pump(WidgetTester tester, {double width = 1280}) async {
    await tester.binding.setSurfaceSize(Size(width, 1600));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(_wrap(const FamilyView(), width: width));
    await tester.pumpAndSettle();
  }

  testWidgets('M3-2: sem pessoas nem aparelhos → estado vazio com "Nova pessoa" e "Convidar aparelho"', (tester) async {
    await pump(tester);
    expect(find.text(tr.familiaTituloPessoas), findsOneWidget);
    expect(find.byKey(const Key('family_people_empty')), findsOneWidget);
    expect(find.text(tr.nenhumDependenteAinda), findsOneWidget);
    expect(find.byKey(const Key('family_new_person_btn')), findsOneWidget);
    expect(find.byKey(const Key('family_invite_btn')), findsOneWidget);
    expect(find.byKey(const Key('family_unassigned_section')), findsNothing);
    expect(find.byKey(const Key('family_alerts_banner')), findsNothing);
  });

  testWidgets('M3-2: cartão da pessoa — resumo, ícones dos aparelhos, regra mais gasta, alertas', (tester) async {
    api.people = FamilyPeopleDto(
      people: [
        _person('p1', 'Pedro', [_dev('DEV-PC', 'PC do Pedro', kind: 'desktop'), _dev('DEV-CEL', 'Celular do Pedro')],
            today: 6000, rules: [_rule('redes', 'Redes sociais', 2880, 3600, ['DEV-PC', 'DEV-CEL'])]),
        _person('p2', 'Laura', [_dev('DEV-TAB', 'Tablet', kind: 'tablet')], today: 1500),
      ],
      unassigned: const [], guardians: const [],
      error: null,
    );
    api.alerts = [_alert('DEV-CEL'), _alert('DEV-PC'), _alert('DEV-TAB', unread: false), _alert('DEV-OUTRO')];
    await pump(tester);
    expect(find.byKey(const Key('family_person_card_p1')), findsOneWidget);
    expect(find.text('Pedro'), findsOneWidget);
    expect(find.text(tr.pessoaResumo(2, '1h 40min')), findsOneWidget);
    expect(find.text(tr.pessoaResumo(1, '25min')), findsOneWidget);
    expect(find.byKey(const Key('family_person_devicon_DEV-PC')), findsOneWidget);
    expect(find.byKey(const Key('family_person_devicon_DEV-CEL')), findsOneWidget);
    expect(find.byKey(const Key('family_person_toprule_p1')), findsOneWidget);
    expect(find.text('Redes sociais'), findsOneWidget);
    expect(find.text('48min / 1h 00min'), findsOneWidget);
    // alertas não lidos dos aparelhos da pessoa (lido e de outro aparelho não contam)
    expect(find.text(tr.alertasChip(2)), findsOneWidget);
    expect(find.byKey(const Key('family_person_ok_p2')), findsOneWidget);
    // faixa de alertas: só os não lidos (3)
    expect(find.byKey(const Key('family_alerts_banner')), findsOneWidget);
    expect(find.textContaining(tr.alertasNovosBanner(3)), findsOneWidget);
    // Laura sem regra: sem barra
    expect(find.byKey(const Key('family_person_toprule_p2')), findsNothing);
    expect(find.byKey(const Key('family_people_empty')), findsNothing);
  });

  testWidgets('M3-2: Responsáveis mostra este aparelho como "você"', (tester) async {
    await pump(tester);
    expect(find.text(tr.responsaveis), findsOneWidget);
    expect(find.byKey(const Key('family_guardian_self')), findsOneWidget);
    expect(find.textContaining(tr.voceSufixo, findRichText: true), findsOneWidget);
    expect(find.textContaining('PC do escritório', findRichText: true), findsOneWidget);
  });

  testWidgets('M35-GUARDIAN-LIST: corresponsável sem pessoa aparece em Responsáveis, não em "sem pessoa"', (tester) async {
    api.people = FamilyPeopleDto(
      people: const [],
      unassigned: const [],
      guardians: [_dev('DEV-CO', 'PC escritorio', kind: 'desktop')],
      error: null,
    );
    await pump(tester);
    expect(find.byKey(const Key('family_guardian_dev_DEV-CO')), findsOneWidget);
    expect(find.descendant(of: find.byKey(const Key('family_guardian_dev_DEV-CO')), matching: find.text('PC escritorio')),
        findsOneWidget);
    expect(find.byKey(const Key('family_unassigned_section')), findsNothing);
    expect(find.byKey(const Key('family_unassigned_DEV-CO')), findsNothing);
  });

  testWidgets('M3-5c: "Sair da família" só aparece com outro responsável', (tester) async {
    await pump(tester);
    expect(find.byKey(const Key('family_leave_btn')), findsNothing);
    api.canLeave = true;
    await tester.pumpWidget(const SizedBox());
    await pump(tester);
    expect(find.byKey(const Key('family_leave_btn')), findsOneWidget);
  });

  testWidgets('M3-5c: sair pede confirmação, chama a API e volta ao início', (tester) async {
    api.canLeave = true;
    var left = 0;
    await tester.binding.setSurfaceSize(const Size(1280, 1600));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(_wrap(FamilyView(onLeftFamily: () => left++)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_leave_btn')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_leave_dialog')), findsOneWidget);
    // Cancelar não sai.
    await tester.tap(find.byKey(const Key('family_leave_cancel_btn')));
    await tester.pumpAndSettle();
    expect(api.leaveCalls, 0);
    await tester.tap(find.byKey(const Key('family_leave_btn')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_leave_confirm_btn')));
    await tester.pumpAndSettle();
    expect(api.leaveCalls, 1);
    expect(left, 1);
  });

  testWidgets('M3-5c: erro ao sair (sem nuvem) mostra a mensagem e não volta ao início', (tester) async {
    api.canLeave = true;
    api.leaveResult = const ActionFeedback(success: false, message: 'Não deu para avisar os outros responsáveis agora.');
    var left = 0;
    await tester.binding.setSurfaceSize(const Size(1280, 1600));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(_wrap(FamilyView(onLeftFamily: () => left++)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_leave_btn')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_leave_confirm_btn')));
    await tester.pumpAndSettle();
    expect(left, 0);
    expect(find.textContaining('Não deu para avisar'), findsOneWidget);
  });

  testWidgets('M3-2: criar pessoa (Dependente) e erro de nome repetido', (tester) async {
    await pump(tester);
    await tester.tap(find.byKey(const Key('family_new_person_btn')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('family_person_name_field')), 'Pedro');
    await tester.tap(find.byKey(const Key('family_person_save_btn')));
    await tester.pumpAndSettle();
    expect(api.created, ['Pedro|DEPENDENTE']);
    expect(find.byKey(const Key('family_person_name_field')), findsNothing);

    api.createError = 'Já existe uma pessoa com esse nome.';
    await tester.tap(find.byKey(const Key('family_new_person_btn')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('family_person_name_field')), 'pedro');
    await tester.tap(find.byKey(const Key('family_person_save_btn')));
    await tester.pumpAndSettle();
    // diálogo continua aberto e mostra o erro
    expect(find.byKey(const Key('family_person_name_field')), findsOneWidget);
    expect(find.text('Já existe uma pessoa com esse nome.'), findsOneWidget);
  });

  testWidgets('M3-2: aparelho sem pessoa → Mover para… uma pessoa', (tester) async {
    api.people = FamilyPeopleDto(
      people: [_person('p1', 'Pedro', const [])],
      unassigned: [_dev('DEV-A', 'Celular antigo')],
      guardians: const [],
      error: null,
    );
    await pump(tester);
    expect(find.byKey(const Key('family_unassigned_section')), findsOneWidget);
    expect(find.byKey(const Key('family_unassigned_DEV-A')), findsOneWidget);
    await tester.tap(find.byKey(const Key('family_device_menu_DEV-A')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_move_DEV-A_p1')));
    await tester.pumpAndSettle();
    expect(api.assigned, ['DEV-A>p1']);
  });

  testWidgets('M3-2 (D2): desconectado mostra Reconectar e Excluir; Excluir pede confirmação', (tester) async {
    api.people = FamilyPeopleDto(
      people: const [],
      unassigned: [_dev('DEV-OLD', 'Emulador', disconnected: true), _dev('DEV-ON', 'Celular')],
      guardians: const [],
      error: null,
    );
    await pump(tester);
    expect(find.byKey(const Key('family_disconnected_DEV-OLD')), findsOneWidget);
    expect(find.byKey(const Key('family_disconnected_DEV-ON')), findsNothing);
    expect(find.byKey(const Key('family_reconnect_DEV-OLD')), findsOneWidget);
    expect(find.byKey(const Key('family_delete_device_DEV-ON')), findsNothing, reason: 'ativo não se exclui');
    await tester.tap(find.byKey(const Key('family_delete_device_DEV-OLD')));
    await tester.pumpAndSettle();
    expect(find.text(tr.excluirAparelhoConfirmar('Emulador')), findsOneWidget);
    await tester.tap(find.text(tr.cancelar));
    await tester.pumpAndSettle();
    expect(api.deletedDevices, isEmpty);
    await tester.tap(find.byKey(const Key('family_delete_device_DEV-OLD')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_confirm_delete_device_DEV-OLD')));
    await tester.pumpAndSettle();
    expect(api.deletedDevices, ['DEV-OLD']);
  });

  testWidgets('M3-2: largura de celular (360) sem estouro, cartões em 1 coluna', (tester) async {
    api.people = FamilyPeopleDto(
      people: [
        _person('p1', 'Pedro com um nome bem comprido para testar o corte', [
          for (var i = 0; i < 8; i++) _dev('DEV-$i', 'Aparelho $i'),
        ], rules: [_rule('r', 'Regra com nome muito longo para caber na barra', 4000, 3600, ['DEV-0'])], today: 4000),
        _person('p2', 'Laura', const []),
      ],
      unassigned: [_dev('DEV-X', 'Aparelho sem pessoa com nome comprido', disconnected: true)],
      guardians: const [],
      error: null,
    );
    api.alerts = [_alert('DEV-0')];
    await pump(tester, width: 360);
    expect(tester.takeException(), isNull);
    final a = tester.getTopLeft(find.byKey(const Key('family_person_card_p1')));
    final b = tester.getTopLeft(find.byKey(const Key('family_person_card_p2')));
    expect(a.dx, b.dx, reason: '1 coluna: mesma coluna');
    expect(b.dy, greaterThan(a.dy));
  });

  testWidgets('M3-2: largura de desktop → 2 cartões lado a lado', (tester) async {
    api.people = FamilyPeopleDto(
      people: [_person('p1', 'Pedro', const []), _person('p2', 'Laura', const [])],
      unassigned: const [], guardians: const [],
      error: null,
    );
    await pump(tester, width: 1280);
    final a = tester.getTopLeft(find.byKey(const Key('family_person_card_p1')));
    final b = tester.getTopLeft(find.byKey(const Key('family_person_card_p2')));
    expect(a.dy, b.dy);
    expect(b.dx, greaterThan(a.dx));
  });

  testWidgets('M3-2: erro ao carregar as pessoas não derruba a tela', (tester) async {
    api.people = const FamilyPeopleDto(people: [], unassigned: [], guardians: [], error: 'Banco de dados indisponível.');
    await pump(tester);
    expect(tester.takeException(), isNull);
    expect(find.text('Banco de dados indisponível.'), findsOneWidget);
  });
}
