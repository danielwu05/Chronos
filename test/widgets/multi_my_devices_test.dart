import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart' show ActionFeedback;
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/my_devices_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Widget _wrap(Widget child) => MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: Scaffold(body: child),
    );

MyDeviceDto _dev(String id, String name, String kind,
        {bool me = false, bool online = true, int today = 0, String version = '', bool needsUpdate = false}) =>
    MyDeviceDto(
      appVersion: version,
      needsUpdate: needsUpdate,
      deviceId: id,
      name: name,
      kind: kind,
      platform: kind == 'phone' ? 'android' : 'linux',
      isThis: me,
      lastSeenUtc: PlatformInt64Util.from(DateTime.now().millisecondsSinceEpoch ~/ 1000 - 7200),
      online: online,
      todaySeconds: PlatformInt64Util.from(today),
    );

SyncGroupStatusDto _st({bool cloud = true, bool joined = false, bool has = false, bool parental = false}) =>
    SyncGroupStatusDto(
      cloudConnected: cloud,
      joined: joined,
      cloudHasGroup: has,
      isParental: parental,
    );

void main() {
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));
  setUp(() => appLocale.value = const Locale('pt'));

  Future<void> pump(WidgetTester tester, Widget w) async {
    tester.view.physicalSize = const Size(1200, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(_wrap(w));
    await tester.pumpAndSettle();
  }

  testWidgets('VERSION-COMPAT: cada cartão mostra a versão; o que está atrás pede para atualizar', (tester) async {
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [
          _dev('DEV-A', 'PC', 'desktop', me: true, version: '1.3.1'),
          _dev('DEV-B', 'Celular', 'phone', version: '1.3.0', needsUpdate: true),
          _dev('DEV-C', 'Antigo', 'laptop'),
        ],
        loadStatusOverride: () async => _st(joined: true, has: true),
        loadProviderOverride: () async => 'WebDAV',
      ),
    );
    expect(find.descendant(of: find.byKey(const Key('my_device_DEV-A')), matching: find.text('v1.3.1')), findsOneWidget);
    expect(find.descendant(of: find.byKey(const Key('my_device_DEV-B')), matching: find.text('v1.3.0')), findsOneWidget);
    expect(find.byKey(const Key('device_needs_update_DEV-B')), findsOneWidget);
    expect(find.byKey(const Key('device_needs_update_DEV-A')), findsNothing);
    expect(find.textContaining('Atualize este aparelho', findRichText: true), findsOneWidget);
    // aparelho que não anuncia a versão (anterior à 1.3.1): "versão desconhecida", sem pedir atualização
    expect(find.descendant(of: find.byKey(const Key('my_device_DEV-C')), matching: find.text('versão desconhecida')),
        findsOneWidget);
  });

  testWidgets('sem nuvem: aviso para conectar e só este aparelho', (tester) async {
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [_dev('DEV-A', 'PC do quarto', 'desktop', me: true)],
        loadStatusOverride: () async => _st(cloud: false),
        loadProviderOverride: () async => '',
      ),
    );
    expect(find.byKey(const Key('my_devices_no_cloud')), findsOneWidget);
    expect(find.text('1 aparelho'), findsOneWidget);
    expect(find.text('Este aparelho'), findsOneWidget);
  });

  testWidgets('nuvem sem grupo: criar exige senhas iguais e chama criar', (tester) async {
    String? created;
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [_dev('DEV-A', 'PC', 'desktop', me: true)],
        loadStatusOverride: () async => _st(has: false),
        loadProviderOverride: () async => 'WebDAV',
        createOverride: (p) async {
          created = p;
          return const ActionFeedback(success: true, message: 'ok');
        },
      ),
    );
    expect(find.byKey(const Key('my_devices_create_group')), findsOneWidget);
    expect(find.text('Aparelhos ligados à sua nuvem WebDAV'), findsOneWidget);
    await tester.enterText(find.byKey(const Key('sync_password_field')), 'segredo-1');
    await tester.enterText(find.byKey(const Key('sync_password_confirm_field')), 'segredo-2');
    await tester.tap(find.byKey(const Key('sync_group_submit')));
    await tester.pumpAndSettle();
    expect(created, isNull);
    expect(find.text(tr.senhasNaoConferem), findsOneWidget);
    await tester.enterText(find.byKey(const Key('sync_password_confirm_field')), 'segredo-1');
    await tester.tap(find.byKey(const Key('sync_group_submit')));
    await tester.pumpAndSettle();
    expect(created, 'segredo-1');
  });

  testWidgets('nuvem com grupo: entrar mostra o erro da senha errada', (tester) async {
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [_dev('DEV-B', 'Celular', 'phone', me: true)],
        loadStatusOverride: () async => _st(has: true),
        loadProviderOverride: () async => 'Google Drive',
        joinOverride: (p) async => const ActionFeedback(success: false, message: 'Senha da sincronização incorreta.'),
      ),
    );
    expect(find.byKey(const Key('my_devices_join_group')), findsOneWidget);
    expect(find.byKey(const Key('sync_password_confirm_field')), findsNothing);
    await tester.enterText(find.byKey(const Key('sync_password_field')), 'errada');
    await tester.tap(find.byKey(const Key('sync_group_submit')));
    await tester.pumpAndSettle();
    expect(find.text('Senha da sincronização incorreta.'), findsOneWidget);
  });

  testWidgets('no grupo: cartões por aparelho e renomear/trocar tipo', (tester) async {
    final calls = <List<String?>>[];
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [
          _dev('DEV-A', 'PC do quarto', 'desktop', me: true, today: 4320),
          _dev('DEV-B', 'Celular', 'phone', online: false),
        ],
        loadStatusOverride: () async => _st(joined: true, has: true),
        loadProviderOverride: () async => 'WebDAV',
        labelOverride: (id, n, k) async {
          calls.add([id, n, k]);
          return const ActionFeedback(success: true, message: 'ok');
        },
      ),
    );
    expect(find.byKey(const Key('my_devices_join_group')), findsNothing);
    expect(find.text('2 aparelhos'), findsOneWidget);
    expect(find.text('Hoje: 1h 12min'), findsOneWidget);
    expect(find.text('Visto há 2 h'), findsOneWidget);
    expect(find.text('Celular · Android'), findsOneWidget);

    await tester.tap(find.byKey(const Key('rename_device_DEV-B')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('device_edit_name')), 'Celular do Pedro');
    await tester.tap(find.byKey(const Key('device_kind_tablet')));
    await tester.pump();
    await tester.tap(find.byKey(const Key('device_edit_save')));
    await tester.pumpAndSettle();
    expect(calls, [
      ['DEV-B', 'Celular do Pedro', 'tablet']
    ]);
  });
  testWidgets('M35-MODE-RELOAD: entrar na família pelo convite avisa o app para reler o modo (abas do responsável/filho)',
      (tester) async {
    var reloads = 0;
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [_dev('DEV-A', 'PC', 'desktop', me: true)],
        loadStatusOverride: () async => _st(joined: true, has: true),
        loadProviderOverride: () async => 'WebDAV',
        acceptInviteOverride: (_) async => true,
        onJoinedFamily: () => reloads++,
      ),
    );
    await tester.tap(find.byKey(const Key('my_devices_accept_invite_btn')));
    await tester.pumpAndSettle();
    expect(reloads, 1);
  });

  testWidgets('M34-GROUP-BANNER: aparelho da família (parental, entrou pelo convite) não oferece recriar o grupo',
      (tester) async {
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [_dev('DEV-A', 'Celular', 'phone', me: true)],
        loadStatusOverride: () async => _st(joined: true, has: false, parental: true),
        loadProviderOverride: () async => 'WebDAV',
      ),
    );
    expect(find.byKey(const Key('my_devices_create_group')), findsNothing);
    expect(find.text(tr.meusAparelhosRecriarTitulo), findsNothing);
    expect(find.text(tr.recriarGrupo), findsNothing);
  });

  testWidgets('já no grupo mas a nuvem não tem o grupo: oferece recriar com a mesma chave', (tester) async {
    String? created;
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [_dev('DEV-A', 'PC', 'desktop', me: true)],
        loadStatusOverride: () async => _st(joined: true, has: false),
        loadProviderOverride: () async => 'WebDAV',
        createOverride: (p) async {
          created = p;
          return const ActionFeedback(success: true, message: 'ok');
        },
      ),
    );
    expect(find.byKey(const Key('my_devices_create_group')), findsOneWidget);
    expect(find.text(tr.meusAparelhosRecriarTitulo), findsOneWidget);
    expect(find.text(tr.recriarGrupo), findsOneWidget);
    await tester.enterText(find.byKey(const Key('sync_password_field')), 'segredo-9');
    await tester.enterText(find.byKey(const Key('sync_password_confirm_field')), 'segredo-9');
    await tester.tap(find.byKey(const Key('sync_group_submit')));
    await tester.pumpAndSettle();
    expect(created, 'segredo-9');
  });

  testWidgets('remover outro aparelho da lista: pede confirmação, não aparece neste e remove da lista',
      (tester) async {
    final devices = [
      _dev('DEV-A', 'PC do quarto', 'desktop', me: true),
      _dev('DEV-OLD', 'Celular antigo', 'phone', online: false),
    ];
    final removed = <String>[];
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => List.of(devices),
        loadStatusOverride: () async => _st(joined: true, has: true),
        loadProviderOverride: () async => 'WebDAV',
        removeOverride: (id) async {
          removed.add(id);
          devices.removeWhere((d) => d.deviceId == id);
          return const ActionFeedback(success: true, message: 'Aparelho removido da lista.');
        },
      ),
    );

    expect(find.byKey(const Key('remove_device_DEV-A')), findsNothing);
    expect(find.byKey(const Key('remove_device_DEV-OLD')), findsOneWidget);

    await tester.tap(find.byKey(const Key('remove_device_DEV-OLD')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('device_remove_dialog')), findsOneWidget);
    await tester.tap(find.byKey(const Key('remove_device_confirm')));
    await tester.pumpAndSettle();

    expect(removed, ['DEV-OLD']);
    expect(find.byKey(const Key('my_device_DEV-OLD')), findsNothing);
    expect(find.text('1 aparelho'), findsOneWidget);
  });

  testWidgets('grupos de outro aparelho: botão Copiar para este aparelho vira Já neste aparelho após copiar',
      (tester) async {
    final otherRules = [
      DeviceGroupRuleDto(
        sourceDeviceId: 'DEV-B',
        entityId: 'social',
        displayName: 'Redes Sociais',
        dailyQuotaSeconds: PlatformInt64Util.from(1800),
        isBlockedCompletely: false,
        targetType: 'GROUP',
        alreadyOnThisDevice: false,
        deviceScope: const ['DEV-B'],
      ),
      DeviceGroupRuleDto(
        sourceDeviceId: 'DEV-B',
        entityId: 'jogos',
        displayName: 'Jogos',
        dailyQuotaSeconds: PlatformInt64Util.from(3600),
        isBlockedCompletely: false,
        targetType: 'GROUP',
        alreadyOnThisDevice: true,
        deviceScope: const ['DEV-B', 'DEV-A'],
      ),
    ];
    final copiedCalls = <(String, String)>[];

    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [
          _dev('DEV-A', 'PC do quarto', 'desktop', me: true),
          _dev('DEV-B', 'Celular', 'phone', online: true),
        ],
        loadStatusOverride: () async => _st(joined: true, has: true),
        loadProviderOverride: () async => 'WebDAV',
        loadOtherRulesOverride: () async => List.of(otherRules),
        copyOverride: (src, eid) async {
          copiedCalls.add((src, eid));
          final idx = otherRules.indexWhere((r) => r.sourceDeviceId == src && r.entityId == eid);
          if (idx >= 0) {
            final cur = otherRules[idx];
            otherRules[idx] = DeviceGroupRuleDto(
              sourceDeviceId: cur.sourceDeviceId,
              entityId: cur.entityId,
              displayName: cur.displayName,
              dailyQuotaSeconds: cur.dailyQuotaSeconds,
              isBlockedCompletely: cur.isBlockedCompletely,
              targetType: cur.targetType,
              alreadyOnThisDevice: true,
              deviceScope: const ['DEV-B', 'DEV-A'],
            );
          }
          return const ActionFeedback(success: true, message: 'Grupo copiado para este aparelho.');
        },
      ),
    );

    expect(find.text('Redes Sociais'), findsOneWidget);
    expect(find.text('Jogos'), findsOneWidget);

    final copyBtn = find.byKey(const Key('copy_rule_DEV-B_social'));
    expect(copyBtn, findsOneWidget);
    expect(find.text('Copiar para este aparelho'), findsOneWidget);

    final alreadyBtn = find.byKey(const Key('copy_rule_DEV-B_jogos'));
    expect(alreadyBtn, findsOneWidget);
    expect(find.text('Já neste aparelho'), findsOneWidget);
    expect(tester.widget<ButtonStyleButton>(alreadyBtn).onPressed, isNull);

    await tester.tap(copyBtn);
    await tester.pumpAndSettle();

    expect(copiedCalls, [('DEV-B', 'social')]);
    expect(find.text('Copiar para este aparelho'), findsNothing);
    expect(find.text('Já neste aparelho'), findsNWidgets(2));
    expect(tester.widget<ButtonStyleButton>(find.byKey(const Key('copy_rule_DEV-B_social'))).onPressed, isNull);
  });

  testWidgets('sem nuvem ou sem outros aparelhos: aviso e nenhum botão de copiar', (tester) async {
    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [_dev('DEV-A', 'PC do quarto', 'desktop', me: true)],
        loadStatusOverride: () async => _st(cloud: false),
        loadProviderOverride: () async => '',
        loadOtherRulesOverride: () async => [
          DeviceGroupRuleDto(
            sourceDeviceId: 'DEV-B',
            entityId: 'social',
            displayName: 'Redes Sociais',
            dailyQuotaSeconds: PlatformInt64Util.from(1800),
            isBlockedCompletely: false,
            targetType: 'GROUP',
            alreadyOnThisDevice: false,
            deviceScope: const ['DEV-B'],
          ),
        ],
      ),
    );
    expect(find.byKey(const Key('my_devices_no_cloud')), findsOneWidget);
    expect(find.text('Copiar para este aparelho'), findsNothing);

    await pump(
      tester,
      MyDevicesView(
        loadDevicesOverride: () async => [_dev('DEV-A', 'PC do quarto', 'desktop', me: true)],
        loadStatusOverride: () async => _st(cloud: true, joined: true, has: true),
        loadProviderOverride: () async => 'WebDAV',
        loadOtherRulesOverride: () async => const [],
      ),
    );
    expect(find.byKey(const Key('my_devices_no_other_devices')), findsOneWidget);
    expect(find.text('Copiar para este aparelho'), findsNothing);
  });
}
