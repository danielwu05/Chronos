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
  archiveSha256: 'abc',
  archiveSize: 1,
  guardSha256: '',
  pageUrl: _page,
);

class _FakeService extends UpdateService {
  _FakeService(String os, this.result) : super(osOverride: os, installRootOverride: '/nonexistent');
  final UpdateCheck result;
  int checks = 0, installs = 0;

  /// What the install does; by default it fails.
  Future<String?> Function()? onInstall;

  @override
  Future<UpdateCheck> check() async {
    checks++;
    return result;
  }

  @override
  Future<String?> downloadAndInstall(UpdateInfo info, UpdateProgress onProgress) async {
    installs++;
    onProgress(UpdateStage.installing, null);
    if (onInstall != null) return onInstall!();
    throw StateError('sem rede');
  }
}

const _pageOnly = UpdateInfo(
  version: '9.9.9',
  notes: 'Novidades',
  archiveName: 'x',
  archiveUrl: 'http://127.0.0.1:1/x',
  archiveSha256: '',
  archiveSize: 0,
  guardSha256: '',
  pageUrl: _page,
);

void main() {
  setUp(() => UpdatePrompt.resetForTest(notify: (_, _) async {}));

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

  Future<List<String>> show(WidgetTester tester, UpdateService service, Future<bool> Function() result,
      {UpdateInfo info = _info}) async {
    final opened = <String>[];
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () => showDialog<void>(
            context: context,
            builder: (_) => UpdateDialog(
              info: info,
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

  for (final os in ['linux', 'windows', 'android']) {
    testWidgets('$os offers to update inside the app, with GitHub as a second choice', (tester) async {
      final service = _FakeService(os, (info: _info, upToDate: false));
      final opened = await show(tester, service, () async => true);
      expect(find.text(tr.novaVersaoDoChronosP0('9.9.9')), findsOneWidget);
      expect(find.text(tr.voceEstaNaVersaoP0Deseja(appVersion)), findsOneWidget);
      await tester.tap(find.text(tr.verNoGithub));
      await tester.pumpAndSettle();
      expect(opened, [_page]);
      expect(service.installs, 0);
      expect(find.byType(UpdateDialog), findsOneWidget, reason: 'the update is still on offer');
      await tester.tap(find.text(tr.atualizarAgora));
      await tester.pumpAndSettle();
      expect(service.installs, 1);
      expect(opened, hasLength(1), reason: 'updating never opens the browser');
      expect(find.text(tr.falhaNaAtualizacaoP0('sem rede')), findsOneWidget);
      expect(find.text(tr.tentarNovamente), findsOneWidget);
    });
  }

  testWidgets('a release without a signed package only offers its page', (tester) async {
    final opened =
        await show(tester, _FakeService('android', (info: _pageOnly, upToDate: false)), () async => true, info: _pageOnly);
    expect(find.text(tr.atualizarAgora), findsNothing);
    expect(find.text(tr.voceEstaNaVersaoP0BaixeNaPagina(appVersion)), findsOneWidget);
    await tester.tap(find.text(tr.verNoGithub));
    await tester.pumpAndSettle();
    expect(opened, [_page]);
  });

  testWidgets('Android: after the system installer opens, the user can try again', (tester) async {
    final service = _FakeService('android', (info: _info, upToDate: false))..onInstall = () async => null;
    await show(tester, service, () async => true);
    await tester.tap(find.text(tr.atualizarAgora));
    await tester.pumpAndSettle();
    expect(find.text(tr.confirmeNoInstaladorDoAndroid), findsOneWidget);
    await tester.tap(find.text(tr.atualizarAgora));
    await tester.pumpAndSettle();
    expect(service.installs, 2);
  });

  testWidgets('Windows: waits for the Setup to close the app and says so if it never does', (tester) async {
    final service = _FakeService('windows', (info: _info, upToDate: false))..onInstall = () async => null;
    await show(tester, service, () async => true);
    await tester.tap(find.text(tr.atualizarAgora));
    await tester.pump();
    await tester.pump(const Duration(seconds: 30));
    expect(find.text(tr.chronosVaiFecharEReabrir), findsOneWidget);
    expect(tester.widget<TextButton>(find.widgetWithText(TextButton, tr.depois)).onPressed, isNull);
    await tester.pump(const Duration(minutes: 5));
    await tester.pumpAndSettle();
    expect(find.text(tr.falhaNaAtualizacaoP0(tr.instalacaoNaoTerminou)), findsOneWidget);
    expect(find.text(tr.tentarNovamente), findsOneWidget);
  });

  testWidgets('Windows says it is the latest only when that was confirmed', (tester) async {
    await prompt(tester, _FakeService('windows', (info: null, upToDate: true)));
    expect(find.text(latest), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    await prompt(tester, _FakeService('windows', (info: null, upToDate: false)));
    expect(find.text(unsure), findsOneWidget);
    expect(find.text(latest), findsNothing);
  });

  testWidgets('when the browser does not open, the address is shown', (tester) async {
    for (final result in <Future<bool> Function()>[() async => false, () async => throw StateError('x')]) {
      await show(tester, _FakeService('windows', (info: _info, upToDate: false)), result);
      await tester.tap(find.text(tr.verNoGithub));
      await tester.pumpAndSettle();
      expect(find.text(tr.navegadorNaoAbriuUseOEnderecoP0(_page)), findsOneWidget);
      await tester.tap(find.text(tr.depois));
      await tester.pumpAndSettle();
    }
  });

  for (final os in ['linux', 'windows', 'android']) {
    testWidgets('$os: the check at app start tells about a new version, with a notification once', (tester) async {
      final notes = <String>[];
      UpdatePrompt.resetForTest(notify: (title, body) async => notes.add(title));
      final service = _FakeService(os, (info: _info, upToDate: false));
      await prompt(tester, service, manual: false);
      expect(service.checks, 1);
      expect(find.byType(UpdateDialog), findsOneWidget);
      expect(notes, [tr.novaVersaoDoChronosP0('9.9.9')]);

      // The question is still open: reopening the window must not stack a second one.
      final context = tester.element(find.text('procurar'));
      UpdatePrompt.lastAutoCheck = null;
      await checkAndPromptForUpdate(context, service: service);
      await tester.pumpAndSettle();
      expect(service.checks, 1);
      expect(find.byType(UpdateDialog), findsOneWidget);

      // "Later", then opening the app again: asks again, without repeating the notification.
      await tester.tap(find.text(tr.depois));
      await tester.pumpAndSettle();
      UpdatePrompt.lastAutoCheck = null;
      await prompt(tester, service, manual: false);
      expect(find.byType(UpdateDialog), findsOneWidget);
      expect(notes, hasLength(1));
    });

    testWidgets('$os: an automatic check without news says nothing', (tester) async {
      final notes = <String>[];
      for (final upToDate in [true, false]) {
        UpdatePrompt.resetForTest(notify: (title, body) async => notes.add(title));
        await prompt(tester, _FakeService(os, (info: null, upToDate: upToDate)), manual: false);
        expect(find.byType(SnackBar), findsNothing);
        expect(find.byType(UpdateDialog), findsNothing);
      }
      expect(notes, isEmpty);
    });
  }

  testWidgets('automatic checks keep a minimum gap; the button ignores it', (tester) async {
    final service = _FakeService('linux', (info: null, upToDate: true));
    await prompt(tester, service, manual: false);
    await prompt(tester, service, manual: false);
    expect(service.checks, 1);
    await prompt(tester, service);
    expect(service.checks, 2);
  });

  testWidgets('a failing notification does not hide the dialog', (tester) async {
    UpdatePrompt.resetForTest(notify: (_, _) async => throw StateError('x'));
    await prompt(tester, _FakeService('linux', (info: _info, upToDate: false)), manual: false);
    expect(find.byType(UpdateDialog), findsOneWidget);
  });

  test('the window counts as reopened only after having been hidden', () {
    final t = ReopenDetector();
    bool go(AppLifecycleState s) => t.onState(s);
    expect(go(AppLifecycleState.resumed), isFalse, reason: 'first start is checked elsewhere');
    expect([go(AppLifecycleState.inactive), go(AppLifecycleState.resumed)], [false, false], reason: 'focus only');
    expect([go(AppLifecycleState.inactive), go(AppLifecycleState.hidden), go(AppLifecycleState.paused)], [false, false, false]);
    expect([go(AppLifecycleState.hidden), go(AppLifecycleState.inactive), go(AppLifecycleState.resumed)], [false, false, true]);
    expect(go(AppLifecycleState.resumed), isFalse);
  });

  testWidgets('Linux and Android also say "latest" only when confirmed', (tester) async {
    for (final os in ['linux', 'android']) {
      for (final upToDate in [true, false]) {
        await prompt(tester, _FakeService(os, (info: null, upToDate: upToDate)));
        expect(find.text(upToDate ? latest : unsure), findsOneWidget, reason: os);
        await tester.pumpWidget(const SizedBox());
      }
    }
  });
}
