import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/whitelist_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import '../support/fake_rust_api.dart';

class _WhitelistMockApi extends FakeRustLibApi {
  final List<WhitelistGroupDto> storage;
  final List<String> deletedIds = [];
  final List<String> savedIds = [];

  _WhitelistMockApi(this.storage) : super(whitelistGroups: storage);

  @override
  Future<List<WhitelistGroupDto>> crateApiSimpleGetAllWhitelistGroups() async {
    return List.of(storage);
  }

  @override
  Future<ActionFeedback> crateApiSimpleSaveWhitelistGroup({
    required String groupId,
    required String displayName,
    required String items,
  }) async {
    savedIds.add(groupId);
    final idx = storage.indexWhere((g) => g.groupId == groupId);
    final group = WhitelistGroupDto(
      groupId: groupId,
      displayName: displayName,
      items: items,
      createdAtUtc: 1700000000,
    );
    if (idx != -1) {
      storage[idx] = group;
    } else {
      storage.add(group);
    }
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<ActionFeedback> crateApiSimpleDeleteWhitelistGroup({
    required String groupId,
  }) async {
    deletedIds.add(groupId);
    storage.removeWhere((g) => g.groupId == groupId);
    return const ActionFeedback(success: true, message: 'ok');
  }
}

void main() {
  setUpAll(() {
    setAppLanguageCode('pt-BR');
  });

  group('Whitelist Service Unit Tests', () {
    test('migração junta 2 grupos em 1 sem duplicar itens', () async {
      final initialGroups = [
        const WhitelistGroupDto(
          groupId: 'wl_study',
          displayName: 'Estudos',
          items: '{"apps":[{"name":"VS Code","exec":"code"}],"sites":["docs.python.org","github.com"]}',
          createdAtUtc: 1700000000,
        ),
        const WhitelistGroupDto(
          groupId: 'wl_work',
          displayName: 'Trabalho',
          items: '{"apps":[{"name":"VS Code","exec":"code"},{"name":"Slack","exec":"slack"}],"sites":["github.com","linear.app"]}',
          createdAtUtc: 1700000000,
        ),
      ];

      final parsed = WhitelistService.parseAllGroups(initialGroups);

      // Verificação de desduplicação
      // Apps: VS Code (duplicado entre os dois grupos) + Slack = 2 apps
      expect(parsed.apps.length, 2);
      expect(parsed.apps.map((a) => a.name).toSet(), {'VS Code', 'Slack'});

      // Sites: docs.python.org, github.com (duplicado), linear.app = 3 sites
      expect(parsed.sites.length, 3);
      expect(parsed.sites.toSet(), {'docs.python.org', 'github.com', 'linear.app'});

      // Migração com API
      final mock = _WhitelistMockApi(List.of(initialGroups));
      RustLib.initMock(api: mock);
      addTearDown(RustLib.dispose);

      final migrated = await WhitelistService.migrateIfNeeded(mock.storage);

      expect(migrated.length, 1);
      expect(migrated.first.groupId, kWhitelistMainGroupId);
      expect(mock.deletedIds, containsAll(['wl_study', 'wl_work']));
      expect(mock.storage.length, 1);
      expect(mock.storage.first.groupId, kWhitelistMainGroupId);
    });

    test('remover item da lista serializada', () {
      const jsonStr = '{"apps":[{"name":"Firefox","exec":"firefox"},{"name":"Code","exec":"code"}],"sites":["google.com","flutter.dev"]}';

      final removedApp = WhitelistService.removeItemFromJson(
        jsonStr,
        type: WhitelistItemType.app,
        identifier: 'firefox',
        displayName: 'Firefox',
      );
      final parsedAfterApp = WhitelistService.parseItemsString(removedApp);
      expect(parsedAfterApp.apps.length, 1);
      expect(parsedAfterApp.apps.first.name, 'Code');

      final removedSite = WhitelistService.removeItemFromJson(
        removedApp,
        type: WhitelistItemType.site,
        identifier: 'google.com',
      );
      final parsedAfterSite = WhitelistService.parseItemsString(removedSite);
      expect(parsedAfterSite.sites.length, 1);
      expect(parsedAfterSite.sites.first, 'flutter.dev');
    });
  });

  group('Whitelist Widget Integration Tests', () {
    testWidgets('exibe lista simples de itens e permite remover com Desfazer', (tester) async {
      tester.view.physicalSize = const Size(1200, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      final storage = [
        const WhitelistGroupDto(
          groupId: 'whitelist_main',
          displayName: 'Lista Branca',
          items: '{"apps":[{"name":"LibreOffice","exec":"libreoffice"}],"sites":["wikipedia.org"]}',
          createdAtUtc: 1700000000,
        ),
      ];

      final api = _WhitelistMockApi(storage);
      RustLib.initMock(api: api);
      addTearDown(RustLib.dispose);

      var updated = 0;
      await tester.pumpWidget(MaterialApp(
        locale: const Locale('pt'),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: RulesView(
            activeEntityId: '',
            onSelectEntity: (_) {},
            onRulesUpdated: () => updated++,
          ),
        ),
      ));
      await tester.pumpAndSettle();

      // Ir para aba Lista Branca
      await tester.tap(find.text(tr.listaBrancaWhitelistP0(2)));
      await tester.pumpAndSettle();

      expect(find.text('LibreOffice'), findsOneWidget);
      expect(find.text('wikipedia.org'), findsOneWidget);

      // Remover o site wikipedia.org
      await tester.tap(find.byTooltip(tr.removerP0DaListaBranca('wikipedia.org')));
      await tester.pumpAndSettle();

      // Confirmar no diálogo
      await tester.tap(find.widgetWithText(FilledButton, tr.remover));
      await tester.pumpAndSettle();

      expect(find.text('wikipedia.org'), findsNothing);
      expect(find.text('LibreOffice'), findsOneWidget);
      expect(find.widgetWithText(SnackBarAction, 'Desfazer'), findsOneWidget);

      // Desfazer remoção
      await tester.tap(find.widgetWithText(SnackBarAction, 'Desfazer'));
      await tester.pumpAndSettle();

      expect(find.text('wikipedia.org'), findsOneWidget);
      expect(find.text(tr.exclusaoDesfeita), findsOneWidget);
    });

    testWidgets('diálogo de whitelist abre em modo adicionar itens à lista branca sem campo de nome de grupo', (tester) async {
      tester.view.physicalSize = const Size(1200, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      final api = _WhitelistMockApi([]);
      RustLib.initMock(api: api);
      addTearDown(RustLib.dispose);

      await tester.pumpWidget(MaterialApp(
        locale: const Locale('pt'),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: const Scaffold(
          body: AddBlockDialog(isWhitelist: true),
        ),
      ));
      await tester.pumpAndSettle();

      expect(find.text('Adicionar itens à lista branca'), findsOneWidget);
      expect(find.text(tr.nomeDoGrupoDeListaBranca), findsNothing);
      expect(find.text(tr.nomeDaSessaoDeFoco), findsNothing);
    });

    testWidgets('exibe mensagem de lista branca vazia quando não há itens', (tester) async {
      tester.view.physicalSize = const Size(1200, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      final api = _WhitelistMockApi([]);
      RustLib.initMock(api: api);
      addTearDown(RustLib.dispose);

      await tester.pumpWidget(MaterialApp(
        locale: const Locale('pt'),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: RulesView(
            activeEntityId: '',
            onSelectEntity: (_) {},
            onRulesUpdated: () {},
          ),
        ),
      ));
      await tester.pumpAndSettle();

      // Ir para aba Lista Branca
      await tester.tap(find.byIcon(Icons.verified_user));
      await tester.pumpAndSettle();

      expect(find.text(tr.nenhumItemNaListaBranca), findsOneWidget);
      expect(find.byKey(const ValueKey('add_whitelist_items_button')), findsOneWidget);
    });
  });
}
