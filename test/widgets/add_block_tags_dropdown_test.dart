import 'dart:ui' show PointerDeviceKind;
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/chronos_dropdown.dart';

import '../support/fake_rust_api.dart';

class _TagTestFakeApi extends FakeRustLibApi {
  List<InstalledAppDto> apps = [];

  @override
  Future<List<InstalledAppDto>> crateApiSimpleGetInstalledApplications() async => apps;
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  late _TagTestFakeApi fakeApi;

  setUpAll(() {
    fakeApi = _TagTestFakeApi();
    RustLib.initMock(api: fakeApi);
  });

  testWidgets('Dropdown de tags lista todas as tags ordenadas com Todas no topo, filtra e limpa', (tester) async {
    final fakeApps = <InstalledAppDto>[
      const InstalledAppDto(
        id: 'game_app',
        name: 'Super Game',
        exec: 'supergame',
        iconName: 'Jogos, Steam',
        iconPath: '',
      ),
      const InstalledAppDto(
        id: 'browser_app',
        name: 'Web Navigator',
        exec: 'webnav',
        iconName: 'Navegadores',
        iconPath: '',
      ),
      const InstalledAppDto(
        id: 'editor_app',
        name: 'Code Studio',
        exec: 'codestudio',
        iconName: 'Desenvolvimento;Produtividade',
        iconPath: '',
      ),
      const InstalledAppDto(
        id: 'player_app',
        name: 'VLC Media',
        exec: 'vlc',
        iconName: 'Mídia',
        iconPath: '',
      ),
    ];

    fakeApi.apps = fakeApps;
    fakeApi.rules = [];
    fakeApi.whitelistGroups = [];

    tester.view.physicalSize = const Size(1366, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(
        body: AddBlockDialog(
          installedAppsLoader: () async => fakeApps,
        ),
      ),
    ));
    await tester.pumpAndSettle();

    // Verifica se todos os 4 apps aparecem inicialmente
    expect(find.text('Super Game'), findsOneWidget);
    expect(find.text('Web Navigator'), findsOneWidget);
    expect(find.text('Code Studio'), findsOneWidget);
    expect(find.text('VLC Media'), findsOneWidget);

    // O dropdown de tags existe
    final dropdownFinder = find.byKey(const ValueKey('app_tags_filter_dropdown'));
    expect(dropdownFinder, findsOneWidget);

    // Abre o dropdown
    await tester.tap(dropdownFinder);
    await tester.pumpAndSettle();

    // Verifica que "Todas" e todas as tags individuais dos apps existem nos itens do dropdown
    // Tags esperadas: Todas, Desenvolvimento, Jogos, Mídia, Navegadores, Produtividade, Steam
    expect(find.widgetWithText(DropdownMenuItem<String>, 'Todas'), findsWidgets);
    expect(find.widgetWithText(DropdownMenuItem<String>, 'Desenvolvimento'), findsWidgets);
    expect(find.widgetWithText(DropdownMenuItem<String>, 'Jogos'), findsWidgets);
    expect(find.widgetWithText(DropdownMenuItem<String>, 'Mídia'), findsWidgets);
    expect(find.widgetWithText(DropdownMenuItem<String>, 'Navegadores'), findsWidgets);
    expect(find.widgetWithText(DropdownMenuItem<String>, 'Produtividade'), findsWidgets);
    expect(find.widgetWithText(DropdownMenuItem<String>, 'Steam'), findsWidgets);

    // Seleciona a tag 'Jogos'
    await tester.tap(find.widgetWithText(DropdownMenuItem<String>, 'Jogos').last, warnIfMissed: false);
    await tester.pumpAndSettle();

    // Apenas Super Game deve aparecer
    expect(find.text('Super Game'), findsOneWidget);
    expect(find.text('Web Navigator'), findsNothing);
    expect(find.text('Code Studio'), findsNothing);
    expect(find.text('VLC Media'), findsNothing);

    // Abre o dropdown e seleciona 'Produtividade'
    await tester.tap(dropdownFinder);
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(DropdownMenuItem<String>, 'Produtividade').last, warnIfMissed: false);
    await tester.pumpAndSettle();

    // Apenas Code Studio deve aparecer
    expect(find.text('Code Studio'), findsOneWidget);
    expect(find.text('Super Game'), findsNothing);
    expect(find.text('Web Navigator'), findsNothing);
    expect(find.text('VLC Media'), findsNothing);

    // Abre o dropdown e seleciona 'Todas' para limpar
    await tester.tap(dropdownFinder);
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(DropdownMenuItem<String>, 'Todas').last, warnIfMissed: false);
    await tester.pumpAndSettle();

    // Todos os apps voltam a aparecer
    expect(find.text('Super Game'), findsOneWidget);
    expect(find.text('Web Navigator'), findsOneWidget);
    expect(find.text('Code Studio'), findsOneWidget);
    expect(find.text('VLC Media'), findsOneWidget);
  });

  testWidgets('Botao Limpar Filtro de Tag em estado vazio reseta para Todas', (tester) async {
    tester.view.physicalSize = const Size(1366, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final fakeApps = <InstalledAppDto>[
      const InstalledAppDto(
        id: 'game_app',
        name: 'Super Game',
        exec: 'supergame',
        iconName: 'Jogos',
        iconPath: '',
      ),
    ];

    fakeApi.apps = fakeApps;
    fakeApi.rules = [];
    fakeApi.whitelistGroups = [];

    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(
        body: AddBlockDialog(
          installedAppsLoader: () async => fakeApps,
        ),
      ),
    ));
    await tester.pumpAndSettle();

    // Digita uma busca no campo de busca de aplicativos que nao encontra nada
    final searchFinder = find.byWidgetPredicate(
      (w) => w is TextField && (w.decoration?.hintText?.contains('Buscar') ?? false),
    );
    await tester.enterText(searchFinder, 'InexistenteXYZ');
    await tester.pumpAndSettle();

    expect(find.text('Super Game'), findsNothing);
    final clearBtnFinder = find.widgetWithText(FilledButton, 'Limpar Filtro de Tag');
    expect(clearBtnFinder, findsOneWidget);

    await tester.ensureVisible(clearBtnFinder);
    await tester.pumpAndSettle();
    await tester.tap(clearBtnFinder);
    await tester.pumpAndSettle();

    expect(find.text('Super Game'), findsOneWidget);
  });

  testWidgets('Com 40 tags, menu tem altura limitada e rola com mouse ate a ultima', (tester) async {
    tester.view.physicalSize = const Size(1366, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    // Cria 40 apps com tags unicas: Tag 01 a Tag 40
    final fakeApps = List.generate(40, (i) {
      final numStr = (i + 1).toString().padLeft(2, '0');
      return InstalledAppDto(
        id: 'app_$numStr',
        name: 'App $numStr',
        exec: 'exec_$numStr',
        iconName: 'Tag $numStr',
        iconPath: '',
      );
    });

    fakeApi.apps = fakeApps;
    fakeApi.rules = [];
    fakeApi.whitelistGroups = [];

    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(
        body: AddBlockDialog(
          installedAppsLoader: () async => fakeApps,
        ),
      ),
    ));
    await tester.pumpAndSettle();

    // O dropdown de tags existe
    final dropdownFinder = find.byKey(const ValueKey('app_tags_filter_dropdown'));
    expect(dropdownFinder, findsOneWidget);

    // Abre o dropdown
    await tester.tap(dropdownFinder);
    await tester.pumpAndSettle();

    // A lista interna do menu popup deve ter altura limitada (<= 360 px, bem menor que 40 * 48 = 1920)
    final menuListViewFinder = find.byType(ListView).last;
    expect(menuListViewFinder, findsOneWidget);

    // O menu e um scrollable e nao exibe Tag 40 inicialmente (fora de vista)
    expect(find.text('Tag 01'), findsWidgets);
    expect(find.text('Tag 40'), findsNothing);

    // O menu tem altura maxima limitada (~350 px)
    final menuSize = tester.getSize(menuListViewFinder);
    expect(menuSize.height, lessThanOrEqualTo(360.0));

    // Rola usando arrasto de mouse (PointerDeviceKind.mouse)
    await tester.drag(menuListViewFinder, const Offset(0, -2000), kind: PointerDeviceKind.mouse);
    await tester.pumpAndSettle();

    // Agora Tag 40 deve estar visivel
    expect(find.text('Tag 40'), findsOneWidget);

    // Seleciona Tag 40
    await tester.tap(find.widgetWithText(DropdownMenuItem<String>, 'Tag 40').last, warnIfMissed: false);
    await tester.pumpAndSettle();

    // Apenas App 40 deve estar visivel na lista
    expect(find.text('App 40'), findsOneWidget);
    expect(find.text('App 01'), findsNothing);
  });

  testWidgets('Aparencia do dropdown usa os tokens de estilo (cardBg, radius, text)', (tester) async {
    tester.view.physicalSize = const Size(1366, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final fakeApps = <InstalledAppDto>[
      const InstalledAppDto(
        id: 'app_1',
        name: 'App Alpha',
        exec: 'alpha',
        iconName: 'Produtividade',
        iconPath: '',
      ),
    ];

    fakeApi.apps = fakeApps;
    fakeApi.rules = [];
    fakeApi.whitelistGroups = [];

    for (final styleId in ChronosStyleId.values) {
      for (final brightness in [Brightness.light, Brightness.dark]) {
        final spec = styleSpecFor(styleId);
        final tokens = spec.tokens(brightness);

        await tester.pumpWidget(MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: spec.toThemeData(brightness),
          home: Scaffold(
            body: AddBlockDialog(
              installedAppsLoader: () async => fakeApps,
            ),
          ),
        ));
        await tester.pumpAndSettle();

        final chronosDropdownFinder = find.byType(ChronosDropdownFormField<String>);
        expect(chronosDropdownFinder, findsOneWidget);

        final dropdownButtonFinder = find.byType(DropdownButton<String>);
        expect(dropdownButtonFinder, findsOneWidget);

        final widget = tester.widget<DropdownButton<String>>(dropdownButtonFinder);
        // Cor do popup menu segue cardBg dos tokens
        expect(widget.dropdownColor, equals(tokens.cardBg));
        // Raio do menu segue radiusSm dos tokens
        expect(widget.borderRadius, equals(BorderRadius.circular(tokens.radiusSm)));
        // Cor do texto segue tokens.text
        expect(widget.style?.color, equals(tokens.text));
      }
    }
  });
}
