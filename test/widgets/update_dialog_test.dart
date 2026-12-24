import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_version.dart';
import 'package:chronos_app/services/update_service.dart';
import 'package:chronos_app/widgets/update_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

const _page = 'https://github.com/o/r/releases/tag/v9.9.9';
const _info = UpdateInfo(
  version: '9.9.9',
  notes: 'Novidades',
  archiveName: 'x',
  archiveUrl: 'http://127.0.0.1:1/x',
  archiveSha256: '',
  archiveSize: 1,
  guardSha256: '',
  pageUrl: _page,
);

class _FakeService extends UpdateService {
  _FakeService(String os, this.result) : super(osOverride: os, installRootOverride: '/nonexistent');
  final UpdateCheck result;
  int checks = 0, installs = 0;

  @override
  Future<UpdateCheck> check() async {
    checks++;
    return result;
  }

  @override
  Future<String> downloadAndInstall(UpdateInfo info, UpdateProgress onProgress) async {
    installs++;
    throw StateError('sem rede');
  }
}

void main() {
  Future<void> prompt(WidgetTester tester, UpdateService service, {bool manual = true}) async {
    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: Scaffold(
        body: Builder(
          builder: (context) => TextButton(
            onPressed: () => checkAndPromptForUpdate(context, manual: manual, service: service),
            child: const Text('procurar'),
          ),
        ),
      ),
    ));
    await tester.tap(find.text('procurar'));
    await tester.pumpAndSettle();
  }

  Future<List<String>> show(WidgetTester tester, UpdateService service, Future<bool> Function() result) async {
    final opened = <String>[];
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () => showDialog<void>(
            context: context,
            builder: (_) => UpdateDialog(
              info: _info,
              service: service,
              openUrl: (url) {
                opened.add(url);
                return result();
              },
            ),
          ),
          child: const Text('abrir'),
        ),
      ),
    ));
    await tester.tap(find.text('abrir'));
    await tester.pumpAndSettle();
    return opened;
  }

  final latest = tr.oChronosJaEstaNaVersao(appVersion);
  final unsure = tr.naoDeuParaConfirmarVersaoNovaP0(appVersion);

  testWidgets('Windows shows the new version and a button for its page, not an install offer', (tester) async {
    await prompt(tester, _FakeService('windows', (info: _info, upToDate: false)));
    expect(find.text(tr.novaVersaoDoChronosP0('9.9.9')), findsOneWidget);
    expect(find.text(tr.voceEstaNaVersaoP0BaixeNaPagina(appVersion)), findsOneWidget);
    expect(find.text(tr.abrirPaginaDaVersao), findsOneWidget);
    expect(find.text(tr.atualizarAgora), findsNothing);
    expect(find.text(latest), findsNothing);
  });

  testWidgets('Windows says it is the latest only when that was confirmed', (tester) async {
    await prompt(tester, _FakeService('windows', (info: null, upToDate: true)));
    expect(find.text(latest), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    await prompt(tester, _FakeService('windows', (info: null, upToDate: false)));
    expect(find.text(unsure), findsOneWidget);
    expect(find.text(latest), findsNothing);
  });

  testWidgets('the page button opens the browser, installs nothing and closes only the dialog', (tester) async {
    final service = _FakeService('windows', (info: _info, upToDate: false));
    final opened = await show(tester, service, () async => true);
    await tester.tap(find.text(tr.abrirPaginaDaVersao));
    await tester.pumpAndSettle();
    expect(opened, [_page]);
    expect(service.installs, 0);
    expect(find.byType(UpdateDialog), findsNothing);
    expect(find.text('abrir'), findsOneWidget, reason: 'app still there');
  });

  testWidgets('when the browser does not open, the address is shown', (tester) async {
    for (final result in <Future<bool> Function()>[() async => false, () async => throw StateError('x')]) {
      await show(tester, _FakeService('windows', (info: _info, upToDate: false)), result);
      await tester.tap(find.text(tr.abrirPaginaDaVersao));
      await tester.pumpAndSettle();
      expect(find.text(tr.navegadorNaoAbriuUseOEnderecoP0(_page)), findsOneWidget);
      await tester.tap(find.text(tr.depois));
      await tester.pumpAndSettle();
    }
  });

  testWidgets('Windows asks nothing by itself at startup; Linux still does', (tester) async {
    final win = _FakeService('windows', (info: _info, upToDate: false));
    await prompt(tester, win, manual: false);
    expect(win.checks, 0);
    expect(find.byType(UpdateDialog), findsNothing);
    await prompt(tester, _FakeService('linux', (info: _info, upToDate: false)), manual: false);
    expect(find.byType(UpdateDialog), findsOneWidget);
  });

  testWidgets('Linux and Android stay as they were', (tester) async {
    for (final os in ['linux', 'android']) {
      await prompt(tester, _FakeService(os, (info: null, upToDate: false)));
      expect(find.text(latest), findsOneWidget, reason: os);
      await tester.pumpWidget(const SizedBox());
    }
    final service = _FakeService('linux', (info: _info, upToDate: false));
    final opened = await show(tester, service, () async => true);
    expect(find.text(tr.voceEstaNaVersaoP0Deseja(appVersion)), findsOneWidget);
    await tester.tap(find.text(tr.atualizarAgora));
    await tester.pumpAndSettle();
    expect(service.installs, 1);
    expect(opened, isEmpty);
    expect(find.text(tr.falhaNaAtualizacaoP0('sem rede')), findsOneWidget);
    expect(find.text(tr.tentarNovamente), findsOneWidget);
  });
}
