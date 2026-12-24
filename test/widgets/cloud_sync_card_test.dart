import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart' show ActionFeedback;
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/cloud_sync_card.dart';
import 'package:chronos_app/widgets/collapsible_section.dart';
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

const _providers = [
  CloudProviderDto(id: 'webdav', name: 'WebDAV', available: true),
  CloudProviderDto(id: 'gdrive', name: 'Google Drive', available: false),
  CloudProviderDto(id: 'onedrive', name: 'OneDrive', available: true),
  CloudProviderDto(id: 'dropbox', name: 'Dropbox', available: false),
];

CloudStatusDto _status({
  bool connected = false,
  String? block,
  bool child = false,
  int tamper = 0,
  List<String> warnings = const [],
  String? lastError,
}) =>
    CloudStatusDto(
      connected: connected,
      provider: connected ? 'webdav' : '',
      providerName: connected ? 'WebDAV' : '',
      label: connected ? 'nuvem.exemplo.com' : '',
      lastSyncUtc: PlatformInt64Util.from(connected ? 1795990000 : 0),
      lastError: lastError,
      lastWarnings: warnings,
      tamperCount: tamper,
      lastTamperUtc: PlatformInt64Util.from(0),
      providers: _providers,
      managedByGuardian: child,
      disconnectBlockReason: block,
    );

void main() {
  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  setUp(() {
    CollapsibleSectionState.resetSessionState();
    appLocale.value = const Locale('pt');
  });

  testWidgets('desconectado: WebDAV conecta com os campos e provedor sem client ID fica desativado',
      (tester) async {
    var status = _status();
    String? gotUrl, gotUser, gotPass;
    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async => status,
      connectWebdavFn: (u, us, p) async {
        gotUrl = u;
        gotUser = us;
        gotPass = p;
        status = _status(connected: true);
        return const ActionFeedback(success: true, message: 'Conectado a nuvem.exemplo.com.');
      },
    )));
    await tester.pumpAndSettle();

    expect(find.text(tr.nuvemDesconectada), findsWidgets);
    final gdrive = tester.widget<OutlinedButton>(find.byKey(const Key('cloud_oauth_gdrive')));
    expect(gdrive.onPressed, isNull, reason: 'sem client ID neste build');
    final onedrive = tester.widget<OutlinedButton>(find.byKey(const Key('cloud_oauth_onedrive')));
    expect(onedrive.onPressed, isNotNull);

    // Campos vazios → recusa sem chamar a API.
    await tester.tap(find.byKey(const Key('cloud_webdav_toggle')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('cloud_webdav_connect')));
    await tester.pumpAndSettle();
    expect(gotUrl, isNull);
    expect(find.text(tr.nuvemCamposObrigatorios), findsOneWidget);

    await tester.enterText(find.byKey(const Key('cloud_webdav_url')), 'https://nuvem.exemplo.com/dav');
    await tester.enterText(find.byKey(const Key('cloud_webdav_user')), 'ana');
    await tester.enterText(find.byKey(const Key('cloud_webdav_password')), 'segredo');
    ScaffoldMessenger.of(tester.element(find.byType(CloudSyncCard))).clearSnackBars();
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.byKey(const Key('cloud_webdav_connect')));
    await tester.tap(find.byKey(const Key('cloud_webdav_connect')));
    await tester.pumpAndSettle();

    expect((gotUrl, gotUser, gotPass), ('https://nuvem.exemplo.com/dav', 'ana', 'segredo'));
    expect(find.byKey(const Key('cloud_connected_label')), findsOneWidget);
  });

  testWidgets('Anti-Burla ligado com o cartão aberto: Desconectar apaga na hora', (tester) async {
    String? block;
    Widget card(bool active) => _wrap(CloudSyncCard(
          initiallyExpanded: true,
          antiCheatActive: active,
          getStatusFn: () async => _status(connected: true, block: block),
        ));
    OutlinedButton button() => tester.widget<OutlinedButton>(find.byKey(const Key('cloud_disconnect')));
    await tester.pumpWidget(card(false));
    await tester.pumpAndSettle();
    expect(button().onPressed, isNotNull);

    block = 'Anti-Burla ativo: não é possível desconectar a nuvem agora.';
    await tester.pumpWidget(card(true));
    await tester.pumpAndSettle();
    expect(button().onPressed, isNull);
    expect(find.text(block), findsOneWidget);
  });

  testWidgets('conectado com Anti-Burla: desconectar fica bloqueado e mostra o motivo', (tester) async {
    var disconnectCalls = 0;
    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async =>
          _status(connected: true, block: 'Anti-Burla ativo: não é possível desconectar a nuvem agora.', tamper: 2),
      disconnectFn: () async {
        disconnectCalls++;
        return const ActionFeedback(success: true, message: 'ok');
      },
    )));
    await tester.pumpAndSettle();

    final btn = tester.widget<OutlinedButton>(find.byKey(const Key('cloud_disconnect')));
    expect(btn.onPressed, isNull);
    expect(find.textContaining('Anti-Burla ativo'), findsWidgets);
    expect(find.text(tr.nuvemApagamentos(2)), findsOneWidget);
    expect(disconnectCalls, 0);
  });

  testWidgets('conectado sem bloqueio: desconectar pede confirmação e chama a API', (tester) async {
    var connected = true;
    var disconnectCalls = 0;
    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async => _status(connected: connected),
      disconnectFn: () async {
        disconnectCalls++;
        connected = false;
        return const ActionFeedback(success: true, message: 'Nuvem desconectada.');
      },
    )));
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const Key('cloud_disconnect')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('cloud_disconnect_confirm')));
    await tester.pumpAndSettle();
    expect(disconnectCalls, 1);
    expect(find.byKey(const Key('cloud_webdav_toggle')), findsOneWidget);
  });

  testWidgets('filho no modo parental: nuvem do responsável, sem conectar nem desconectar', (tester) async {
    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async => _status(
        connected: true,
        child: true,
        block: 'Modo parental: só o responsável pode desconectar a nuvem.',
      ),
    )));
    await tester.pumpAndSettle();
    expect(find.text(tr.nuvemGerenciadaPeloResponsavel), findsOneWidget);
    expect(find.byKey(const Key('cloud_disconnect')), findsNothing);
    expect(find.byKey(const Key('cloud_webdav_toggle')), findsNothing);
    expect(find.byKey(const Key('cloud_sync_now')), findsOneWidget);
  });

  testWidgets('OAuth: abre a URL no navegador e conclui', (tester) async {
    var status = _status();
    String? opened;
    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async => status,
      oauthBeginFn: (id) async =>
          CloudOAuthStartDto(authUrl: 'https://login.example/authorize?p=$id', error: null),
      openUrlFn: (u) async {
        opened = u;
        return true;
      },
      oauthFinishFn: () async {
        status = _status(connected: true);
        return const ActionFeedback(success: true, message: 'Conectado.');
      },
    )));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('cloud_oauth_onedrive')));
    await tester.pumpAndSettle();
    expect(opened, 'https://login.example/authorize?p=onedrive');
    expect(find.byKey(const Key('cloud_connected_label')), findsOneWidget);
  });

  testWidgets('conectado com avisos da última rodada: mostra em amarelo', (tester) async {
    const aviso = 'O histórico de Celular (DEV-A) ficou conflitante; peça para ele sair e entrar de novo no grupo.';
    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async => _status(
        connected: true,
        warnings: const [aviso],
      ),
    )));
    await tester.pumpAndSettle();
    expect(find.text(tr.nuvemAviso(aviso)), findsOneWidget);
  });

  testWidgets('desconectado com guarda ausente no modo filho/AB: mostra instrução de instalar proteção',
      (tester) async {
    const msg = 'Instale a proteção do Chronos para usar a nuvem neste aparelho';
    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async => _status(
        connected: false,
        child: true,
        lastError: msg,
      ),
    )));
    await tester.pumpAndSettle();
    expect(find.textContaining(msg), findsOneWidget);
  });

  testWidgets('sem Tooltip com mensagem vazia: disconnectBlockReason nulo e provedor disponível',
      (tester) async {
    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async => _status(connected: true, block: null),
    )));
    await tester.pumpAndSettle();

    expect(
      find.ancestor(
        of: find.byKey(const Key('cloud_disconnect')),
        matching: find.byType(Tooltip),
      ),
      findsNothing,
    );

    await tester.pumpWidget(_wrap(CloudSyncCard(
      key: UniqueKey(),
      initiallyExpanded: true,
      getStatusFn: () async => _status(connected: true, block: 'Bloqueio ativo'),
    )));
    await tester.pumpAndSettle();

    final disconnectTooltip = find.ancestor(
      of: find.byKey(const Key('cloud_disconnect')),
      matching: find.byType(Tooltip),
    );
    expect(disconnectTooltip, findsOneWidget);
    expect(tester.widget<Tooltip>(disconnectTooltip).message, 'Bloqueio ativo');

    await tester.pumpWidget(_wrap(CloudSyncCard(
      key: UniqueKey(),
      initiallyExpanded: true,
      getStatusFn: () async => _status(connected: false),
    )));
    await tester.pumpAndSettle();

    expect(
      find.ancestor(
        of: find.byKey(const Key('cloud_oauth_onedrive')),
        matching: find.byType(Tooltip),
      ),
      findsNothing,
    );
    final gdriveTooltip = find.ancestor(
      of: find.byKey(const Key('cloud_oauth_gdrive')),
      matching: find.byType(Tooltip),
    );
    expect(gdriveTooltip, findsOneWidget);
    expect(
      tester.widget<Tooltip>(gdriveTooltip).message,
      tr.nuvemProvedorIndisponivel('Google Drive'),
    );
  });

  testWidgets('provedor sem client ID exibe mensagem de atualizar ou conectar outra nuvem sem acusar tamper',
      (tester) async {
    expect(
      tr.nuvemProvedorIndisponivel('Google Drive'),
      'Google Drive não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem.',
    );
    expect(
      tr.nuvemProvedorIndisponivel('OneDrive'),
      'OneDrive não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem.',
    );
    expect(
      tr.nuvemProvedorIndisponivel('Dropbox'),
      'Dropbox não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem.',
    );

    await tester.pumpWidget(_wrap(CloudSyncCard(
      initiallyExpanded: true,
      getStatusFn: () async => CloudStatusDto(
        connected: true,
        provider: 'gdrive',
        providerName: 'Google Drive',
        label: 'Google Drive',
        lastSyncUtc: PlatformInt64Util.from(1795990000),
        lastError: tr.nuvemProvedorIndisponivel('Google Drive'),
        lastWarnings: const [],
        tamperCount: 0,
        lastTamperUtc: PlatformInt64Util.from(0),
        providers: _providers,
        managedByGuardian: false,
        disconnectBlockReason: null,
      ),
    )));
    await tester.pumpAndSettle();

    expect(
      find.textContaining(
        'Google Drive não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem.',
      ),
      findsOneWidget,
    );
    expect(find.text(tr.nuvemApagamentos(0)), findsNothing);
  });
}
