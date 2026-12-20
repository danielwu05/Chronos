import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/adult_filter_card.dart';
import 'package:chronos_app/widgets/backup_card.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';

import '../support/fake_rust_api.dart';

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  group('settingsSectionMatches', () {
    test('empty query matches everything', () {
      expect(settingsSectionMatches('', ['Backup']), isTrue);
      expect(settingsSectionMatches('   ', ['Backup']), isTrue);
    });
    test('ignores case and accents both ways', () {
      expect(settingsSectionMatches('notificacao', ['Notificações de Desktop']), isTrue);
      expect(settingsSectionMatches('NOTIFICAÇÕES', ['notificacoes']), isTrue);
    });
    test('every word must match', () {
      expect(settingsSectionMatches('filtro adulto', ['Filtro de conteúdo adulto']), isTrue);
      expect(settingsSectionMatches('filtro backup', ['Filtro de conteúdo adulto']), isFalse);
    });
  });

  testWidgets('typing filters sections and shows the empty message', (tester) async {
    RustLib.initMock(api: FakeRustLibApi());
    tester.view.physicalSize = const Size(1366, 2400);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox());
      await tester.pump(const Duration(seconds: 10));
    });

    // Settings start real file reads in initState: mount inside runAsync so they complete.
    await tester.runAsync(() async {
      await tester.pumpWidget(MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: Scaffold(body: GeneralSettingsView(onResetOnboarding: () {}, onSettingsChanged: () {})),
      ));
      for (var i = 0; i < 30; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 100));
        await tester.pump();
        if (find.byType(BackupCard).evaluate().isNotEmpty) break;
      }
    });
    await tester.pump();
    tester.takeException();

    expect(find.byType(BackupCard), findsOneWidget);
    expect(find.byType(AdultFilterCard), findsOneWidget);

    await tester.enterText(find.byType(TextField).first, 'backup');
    await tester.pump();
    expect(find.byType(BackupCard), findsOneWidget);
    expect(find.byType(AdultFilterCard), findsNothing);

    await tester.enterText(find.byType(TextField).first, 'zzzqqq');
    await tester.pump();
    expect(find.byType(BackupCard), findsNothing);
    expect(find.text(tr.configBuscarNenhum('zzzqqq')), findsOneWidget);

    await tester.enterText(find.byType(TextField).first, '');
    await tester.pump();
    expect(find.byType(BackupCard), findsOneWidget);
    expect(find.byType(AdultFilterCard), findsOneWidget);

    // Test searching options from each section opens and displays the option
    final searches = [
      ('modo escuro', tr.modoEscuro),
      ('idioma', tr.idiomaPrincipalTagsAutocompleteSteamApi),
      ('procurar atualizacoes', tr.procurarAtualizacoes),
      ('exportar configuracoes', tr.exportarConfiguracoes),
      ('feriados personalizados', tr.feriadosPersonalizados),
      ('ativar filtro', tr.ativarFiltro),
      ('ao detectar uma burla', tr.aoDetectarUmaBurla),
      ('alertas de tempo de tela restante', tr.alertasDeTempoDeTelaRestante),
      ('atualizar extensoes automaticamente', tr.atualizarExtensoesAutomaticamente),
      ('shorts', tr.bloquearYoutubeShorts),
      ('reels', tr.bloquearInstagramReels),
      ('trocar modo', tr.trocarModoRefazerCadastro),
      ('textos do desafio', tr.textosDoDesafio),
    ];

    for (final (query, expectedText) in searches) {
      await tester.enterText(find.byType(TextField).first, query);
      await tester.pump();
      expect(find.text(expectedText), findsOneWidget, reason: 'Searching for "$query" should show "$expectedText"');
    }

    // Dispose so the daemon reconnect timer is cancelled.
    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });
}
