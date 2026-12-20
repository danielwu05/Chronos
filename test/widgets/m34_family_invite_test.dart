// MULTI M3-4 — convite por link + código (spec docs/superpowers/specs/2026-12-16-multi-m3-familia.md).
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/people.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/family_invite.dart';
import 'package:chronos_app/widgets/family_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

PlatformInt64 _i(int v) => PlatformInt64Util.from(v);
int _nowSecs() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

const _link = 'chronos-invite:v1:AAAAbbbbCCCCdddd';

FamilyJoinRequestDto _req(String inviteId, {String name = 'Tablet', String person = 'Ana', String role = 'DEPENDENTE'}) =>
    FamilyJoinRequestDto(
      inviteId: inviteId,
      deviceId: 'DEV-TAB',
      displayName: name,
      platform: 'android',
      kind: 'tablet',
      personId: 'p1',
      personName: person,
      role: role,
      requestedAtUtc: _i(_nowSecs()),
    );

FamilyInviteStatusDto _status(String state, {String message = '', String person = 'Ana', bool needsPwd = false}) =>
    FamilyInviteStatusDto(
      state: state,
      message: message,
      parentDisplayName: 'PC do Pai',
      personName: person,
      expiresAtUtc: _i(_nowSecs() + 900),
      needsOwnPassword: needsPwd,
    );

class _M34FakeApi extends FakeRustLibApi {
  final calls = <String>[];
  FamilyInviteDto Function(String personId, String pwd)? onCreate;
  List<FamilyJoinRequestDto> requests = [];
  ActionFeedback answerResult = const ActionFeedback(success: true, message: '');
  FamilyInviteStatusDto acceptResult = _status('waiting');
  FamilyInviteStatusDto Function(String pwd)? onAccept;
  List<FamilyInviteStatusDto> statusQueue = [];
  FamilyPeopleDto people = const FamilyPeopleDto(people: [], unassigned: [], guardians: [], error: null);

  void reset() {
    calls.clear();
    requests = [];
    answerResult = const ActionFeedback(success: true, message: '');
    acceptResult = _status('waiting');
    onAccept = null;
    statusQueue = [];
    onCreate = null;
    people = FamilyPeopleDto(
      people: [
        FamilyPersonDto(
          personId: 'p1',
          name: 'Ana',
          role: 'DEPENDENTE',
          colorBg: '#2a2140',
          colorFg: '#c4b5fd',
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
  Future<FamilyInviteDto> crateApiPeopleCreateFamilyInvite({
    required String personId,
    required String role,
    required String guardianPassword,
  }) async {
    calls.add('create:$personId:$role:$guardianPassword');
    return (onCreate ??
        (_, _) => FamilyInviteDto(
              success: true,
              message: '',
              inviteId: 'inv1',
              link: _link,
              code: '12345678',
              expiresAtUtc: _i(_nowSecs() + 900),
              needsGuardianPassword: false,
            ))(personId, guardianPassword);
  }

  @override
  Future<List<FamilyJoinRequestDto>> crateApiPeopleGetFamilyJoinRequests() async {
    calls.add('requests');
    return requests;
  }

  @override
  Future<List<FamilyJoinRequestDto>> crateApiPeopleGetPendingFamilyJoinRequests() async => requests;

  @override
  Future<ActionFeedback> crateApiPeopleAnswerFamilyJoinRequest({
    required String inviteId,
    required bool approve,
    required String name,
  }) async {
    calls.add('answer:$inviteId:$approve:$name');
    if (answerResult.success) requests = requests.where((r) => r.inviteId != inviteId).toList();
    return answerResult;
  }

  @override
  Future<FamilyInviteStatusDto> crateApiPeopleAcceptFamilyInvite({
    required String link,
    required String code,
    required String guardianPassword,
  }) async {
    calls.add(guardianPassword.isEmpty ? 'accept:$link:$code' : 'accept:$link:$code:$guardianPassword');
    return onAccept?.call(guardianPassword) ?? acceptResult;
  }

  @override
  Future<FamilyInviteStatusDto> crateApiPeopleGetFamilyInviteStatus() async {
    calls.add('status');
    if (statusQueue.isEmpty) return _status('none');
    return statusQueue.length == 1 ? statusQueue.first : statusQueue.removeAt(0);
  }

  @override
  Future<ActionFeedback> crateApiPeopleCancelFamilyInvite() async {
    calls.add('cancel');
    statusQueue = [_status('none')];
    return const ActionFeedback(success: true, message: '');
  }

  // Família (para o teste do botão e do aviso de pedidos).
  @override
  Future<FamilyPeopleDto> crateApiPeopleGetFamilyPeople() async => people;
  @override
  Future<List<ParentalAlertDto>> crateApiSyncGetParentalAlerts({required int limit}) async => const [];
  @override
  Future<void> crateApiSyncMarkParentalAlertsSeen() async {}
  @override
  Future<List<MyDeviceDto>> crateApiSyncGetMyDevices() async => const [];
}

Widget _wrap(Widget child) => MaterialApp(
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: Scaffold(body: child),
    );

/// Abre um diálogo num botão e guarda o que ele devolveu.
class _Opener extends StatefulWidget {
  const _Opener(this.open);
  final Future<bool?> Function(BuildContext) open;
  @override
  State<_Opener> createState() => _OpenerState();
}

class _OpenerState extends State<_Opener> {
  bool? result;
  @override
  Widget build(BuildContext context) => Column(children: [
        ElevatedButton(
          key: const Key('open'),
          onPressed: () async {
            final r = await widget.open(context);
            setState(() => result = r);
          },
          child: const Text('abrir'),
        ),
        Text('resultado:$result'),
      ]);
}

const _ana = [(id: 'p1', name: 'Ana'), (id: 'p2', name: 'Bia')];

void main() {
  late _M34FakeApi api;
  setUpAll(() {
    api = _M34FakeApi();
    RustLib.initMock(api: api);
  });
  setUp(() => api.reset());

  Future<void> openParent(WidgetTester tester, {List<({String id, String name})> deps = _ana, String? person}) async {
    await tester.binding.setSurfaceSize(const Size(1000, 1400));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(_wrap(_Opener((c) => FamilyInviteDialog.show(c, dependents: deps, initialPersonId: person))));
    await tester.tap(find.byKey(const Key('open')));
    await tester.pumpAndSettle();
  }

  Future<void> openChild(WidgetTester tester) async {
    await tester.binding.setSurfaceSize(const Size(1000, 1400));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(_wrap(_Opener((c) => FamilyAcceptInviteDialog.show(c))));
    await tester.tap(find.byKey(const Key('open')));
    await tester.pumpAndSettle();
  }

  testWidgets('M3-4 pai: escolhe a pessoa, gera convite e mostra link, código e validade', (tester) async {
    await openParent(tester, person: 'p2');
    expect(find.byKey(const Key('family_invite_dialog')), findsOneWidget);
    await tester.tap(find.byKey(const Key('family_invite_person_p1')));
    await tester.pump();
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('create:p1:DEPENDENTE:'));
    expect(find.byKey(const Key('family_invite_qr')), findsOneWidget);
    expect(tester.widget<SelectableText>(find.byKey(const Key('family_invite_link_text'))).data, _link);
    expect(find.text('1234 5678'), findsOneWidget);
    expect(find.textContaining('Vale até'), findsOneWidget);
    expect(find.byKey(const Key('family_invite_waiting')), findsOneWidget);
    await tester.tap(find.byKey(const Key('family_invite_close_btn')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_invite_dialog')), findsNothing);
  });

  testWidgets('M3-4 pai: sem senha do responsável pede a senha e gera de novo com ela', (tester) async {
    api.onCreate = (pid, pwd) => pwd.isEmpty
        ? FamilyInviteDto(
            success: false,
            message: 'Defina a senha do responsável antes de convidar.',
            inviteId: '',
            link: '',
            code: '',
            expiresAtUtc: _i(0),
            needsGuardianPassword: true,
          )
        : FamilyInviteDto(
            success: true,
            message: '',
            inviteId: 'inv1',
            link: _link,
            code: '12345678',
            expiresAtUtc: _i(_nowSecs() + 900),
            needsGuardianPassword: false,
          );
    await openParent(tester, person: 'p1');
    expect(find.byKey(const Key('family_invite_password_field')), findsNothing);
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_invite_password_field')), findsOneWidget);
    await tester.enterText(find.byKey(const Key('family_invite_password_field')), 'Segredo123');
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    expect(api.calls.last, 'create:p1:DEPENDENTE:Segredo123');
    expect(find.text('1234 5678'), findsOneWidget);
  });

  testWidgets('M3-4 pai: sem dependentes não gera convite e oferece criar a pessoa', (tester) async {
    await openParent(tester, deps: const []);
    expect(find.byKey(const Key('family_invite_no_people')), findsOneWidget);
    final btn = tester.widget<FilledButton>(find.byKey(const Key('family_invite_generate_btn')));
    expect(btn.onPressed, isNull);
  });

  testWidgets('M3-4 pai: erro do Rust aparece e o diálogo continua aberto', (tester) async {
    api.onCreate = (_, _) => FamilyInviteDto(
          success: false,
          message: 'Conecte uma nuvem antes de convidar.',
          inviteId: '',
          link: '',
          code: '',
          expiresAtUtc: _i(0),
          needsGuardianPassword: false,
        );
    await openParent(tester, person: 'p1');
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    expect(find.text('Conecte uma nuvem antes de convidar.'), findsOneWidget);
    expect(find.byKey(const Key('family_invite_dialog')), findsOneWidget);
  });

  testWidgets('M3-4 pai: pedido chega na consulta, aprova com nome editado e fecha', (tester) async {
    await openParent(tester, person: 'p1');
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_join_request_inv1')), findsNothing);
    // Pedido de outro convite não aparece aqui.
    api.requests = [_req('outro')];
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_join_request_outro')), findsNothing);
    api.requests = [_req('outro'), _req('inv1')];
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_join_request_inv1')), findsOneWidget);
    expect(find.textContaining('Tablet'), findsWidgets);
    expect(find.textContaining('Ana'), findsWidgets);
    await tester.enterText(find.byKey(const Key('family_join_name_field')), 'Tablet da Ana');
    await tester.tap(find.byKey(const Key('family_join_approve_btn')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('answer:inv1:true:Tablet da Ana'));
    expect(find.byKey(const Key('family_invite_dialog')), findsNothing);
    expect(find.text('resultado:true'), findsOneWidget);
  });

  testWidgets('M3-4 pai: recusar o pedido', (tester) async {
    await openParent(tester, person: 'p1');
    api.requests = [_req('inv1')];
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_join_reject_btn')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('answer:inv1:false:Tablet'));
    expect(find.byKey(const Key('family_invite_dialog')), findsNothing);
  });

  testWidgets('M3-4 pai: convite vence na tela e para de consultar', (tester) async {
    api.onCreate = (_, _) => FamilyInviteDto(
          success: true,
          message: '',
          inviteId: 'inv1',
          link: _link,
          code: '12345678',
          expiresAtUtc: _i(_nowSecs() - 1),
          needsGuardianPassword: false,
        );
    await openParent(tester, person: 'p1');
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_invite_expired')), findsOneWidget);
    expect(find.byKey(const Key('family_invite_waiting')), findsNothing);
    final n = api.calls.where((c) => c == 'requests').length;
    await tester.pump(const Duration(seconds: 10));
    expect(api.calls.where((c) => c == 'requests').length, n);
  });

  testWidgets('M3-4 filho: envia link + código, espera e entra', (tester) async {
    await openChild(tester);
    expect(find.byKey(const Key('family_accept_dialog')), findsOneWidget);
    final send = find.byKey(const Key('family_accept_send_btn'));
    expect(tester.widget<FilledButton>(send).onPressed, isNull);
    await tester.enterText(find.byKey(const Key('family_accept_link_field')), '  $_link\n');
    await tester.enterText(find.byKey(const Key('family_accept_code_field')), '1234 5678');
    await tester.pump();
    await tester.tap(send);
    await tester.pumpAndSettle();
    expect(api.calls, contains('accept:$_link:1234 5678'));
    expect(find.byKey(const Key('family_accept_waiting')), findsOneWidget);
    expect(find.textContaining('PC do Pai'), findsOneWidget);
    api.statusQueue = [_status('waiting'), _status('joined')];
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_accept_waiting')), findsOneWidget);
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_accept_joined')), findsOneWidget);
    expect(find.textContaining('Ana'), findsWidgets);
    await tester.tap(find.byKey(const Key('family_accept_close_btn')));
    await tester.pumpAndSettle();
    expect(find.text('resultado:true'), findsOneWidget);
  });

  testWidgets('M3-5 pai: "Outro responsável" gera convite de responsável sem pessoa', (tester) async {
    await openParent(tester, person: 'p1');
    expect(find.byKey(const Key('family_invite_guardian')), findsOneWidget);
    await tester.tap(find.byKey(const Key('family_invite_guardian')));
    await tester.pump();
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('create::RESPONSAVEL:'));
    expect(find.text('1234 5678'), findsOneWidget);
    expect(find.textContaining('responsável'), findsWidgets);
  });

  testWidgets('M35-REQ-TEXT pai: pedido de responsável diz "como responsável", sem "aparelho de ."', (tester) async {
    await openParent(tester, person: 'p1');
    await tester.tap(find.byKey(const Key('family_invite_generate_btn')));
    await tester.pumpAndSettle();
    api.requests = [_req('inv1', name: 'PC escritorio', person: '', role: 'RESPONSAVEL')];
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_join_request_inv1')), findsOneWidget);
    expect(find.textContaining('aparelho de .'), findsNothing);
    expect(find.textContaining('como responsável'), findsWidgets);
  });

  testWidgets('M3-5 pai: sem dependentes ainda dá para convidar outro responsável', (tester) async {
    await openParent(tester, deps: const []);
    final gen = find.byKey(const Key('family_invite_generate_btn'));
    expect(tester.widget<FilledButton>(gen).onPressed, isNull);
    await tester.tap(find.byKey(const Key('family_invite_guardian')));
    await tester.pump();
    expect(tester.widget<FilledButton>(gen).onPressed, isNotNull);
  });

  testWidgets('M3-5 entrar: convite de responsável pede a senha própria e reenvia com ela', (tester) async {
    api.onAccept = (pwd) => pwd.isEmpty
        ? _status('error', message: 'Crie a sua senha de responsável (pelo menos 4 caracteres).', needsPwd: true)
        : _status('waiting');
    await openChild(tester);
    expect(find.byKey(const Key('family_accept_own_password_field')), findsNothing);
    await tester.enterText(find.byKey(const Key('family_accept_link_field')), _link);
    await tester.enterText(find.byKey(const Key('family_accept_code_field')), '12345678');
    await tester.pump();
    await tester.tap(find.byKey(const Key('family_accept_send_btn')));
    await tester.pumpAndSettle();
    final pwd = find.byKey(const Key('family_accept_own_password_field'));
    expect(pwd, findsOneWidget);
    expect(tester.widget<TextField>(pwd).obscureText, isTrue);
    expect(find.byKey(const Key('family_accept_waiting')), findsNothing);
    await tester.enterText(pwd, 'senha-mae');
    await tester.pump();
    await tester.tap(find.byKey(const Key('family_accept_send_btn')));
    await tester.pumpAndSettle();
    expect(api.calls.last, 'accept:$_link:12345678:senha-mae');
    expect(find.byKey(const Key('family_accept_waiting')), findsOneWidget);
  });


  testWidgets('M3-4 filho: recusado volta ao formulário com o aviso', (tester) async {
    await openChild(tester);
    await tester.enterText(find.byKey(const Key('family_accept_link_field')), _link);
    await tester.enterText(find.byKey(const Key('family_accept_code_field')), '12345678');
    await tester.pump();
    await tester.tap(find.byKey(const Key('family_accept_send_btn')));
    await tester.pumpAndSettle();
    api.statusQueue = [_status('rejected')];
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_accept_rejected')), findsOneWidget);
    expect(find.byKey(const Key('family_accept_link_field')), findsOneWidget);
  });

  testWidgets('M3-4 filho: erro do Rust (código errado) aparece e não espera', (tester) async {
    api.acceptResult = _status('error', message: 'Código ou link incorretos.');
    await openChild(tester);
    await tester.enterText(find.byKey(const Key('family_accept_link_field')), _link);
    await tester.enterText(find.byKey(const Key('family_accept_code_field')), '00000000');
    await tester.pump();
    await tester.tap(find.byKey(const Key('family_accept_send_btn')));
    await tester.pumpAndSettle();
    expect(find.text('Código ou link incorretos.'), findsOneWidget);
    expect(find.byKey(const Key('family_accept_waiting')), findsNothing);
  });

  testWidgets('M3-4 filho: pedido já enviado reabre esperando; cancelar volta ao formulário', (tester) async {
    api.statusQueue = [_status('waiting')];
    await openChild(tester);
    expect(find.byKey(const Key('family_accept_waiting')), findsOneWidget);
    await tester.tap(find.byKey(const Key('family_accept_cancel_btn')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('cancel'));
    expect(find.byKey(const Key('family_accept_link_field')), findsOneWidget);
  });

  testWidgets('M3-4 Família: "Convidar aparelho" abre o convite e o aviso de pedidos aprova', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 1400));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    api.requests = [_req('inv9', name: 'Celular')];
    await tester.pumpWidget(_wrap(const FamilyView()));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_join_banner')), findsOneWidget);
    await tester.tap(find.byKey(const Key('family_join_open_inv9')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_join_approve_btn')));
    await tester.pumpAndSettle();
    expect(api.calls, contains('answer:inv9:true:Celular'));
    expect(find.byKey(const Key('family_join_banner')), findsNothing);

    await tester.tap(find.byKey(const Key('family_invite_btn')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('family_invite_dialog')), findsOneWidget);
    expect(find.byKey(const Key('family_invite_person_p1')), findsOneWidget);
    expect(find.byKey(const Key('family_invite_local_btn')), findsOneWidget);
  });
}
