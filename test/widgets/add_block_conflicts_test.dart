import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import '../support/fake_rust_api.dart';

class _ConfigurableConflictFake extends FakeRustLibApi {
  List<InstalledAppDto>? installedApps;

  @override
  Future<List<InstalledAppDto>> crateApiSimpleGetInstalledApplications() async =>
      installedApps ?? await super.crateApiSimpleGetInstalledApplications();
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  late _ConfigurableConflictFake fakeApi;

  setUpAll(() {
    fakeApi = _ConfigurableConflictFake();
    RustLib.initMock(api: fakeApi);
  });

  testWidgets('apps already in an all-days group or in the whitelist are not offered', (tester) async {
    fakeApi.rules = [
      RuleItemDto(
        entityId: 'group_games',
        displayName: 'Jogos',
        dailyQuotaSeconds: PlatformInt64Util.from(3600),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'GROUP',
        pattern: '{"apps":[{"name":"Steam","exec":"steam"}],"sites":[]}',
        breathSeconds: 0,
      ),
    ];
    fakeApi.whitelistGroups = [
      WhitelistGroupDto(
        groupId: 'wl_dev',
        displayName: 'Dev',
        items: '{"apps":[{"name":"VS Code","exec":"code"}],"sites":[]}',
        createdAtUtc: PlatformInt64Util.from(0),
      ),
    ];
    fakeApi.installedApps = null;

    tester.view.physicalSize = const Size(1366, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: const Scaffold(body: AddBlockDialog()),
    ));
    await tester.pumpAndSettle();

    expect(find.text('Firefox'), findsWidgets);
    expect(find.text('Steam'), findsNothing, reason: 'Steam is in another all-days group');
    expect(find.text('VS Code'), findsNothing, reason: 'VS Code is in the whitelist');
  });

  testWidgets('partial-day app (Seg/Qua) appears, is refused when group includes Qua, and accepted on Ter/Qui', (tester) async {
    final prevOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      if (details.exceptionAsString().contains('ListTile background color')) return;
      prevOnError?.call(details);
    };
    addTearDown(() => FlutterError.onError = prevOnError);

    fakeApi.rules = [
      RuleItemDto(
        entityId: 'group_games_mw',
        displayName: 'Jogos',
        dailyQuotaSeconds: PlatformInt64Util.from(3600),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'GROUP',
        pattern: '{"apps":[{"name":"Steam","exec":"steam"}],"sites":[]}',
        scheduleJson: '{"days":[1,3]}',
        breathSeconds: 0,
      ),
      RuleItemDto(
        entityId: 'group_all_days',
        displayName: 'Todos os dias',
        dailyQuotaSeconds: PlatformInt64Util.from(1800),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'GROUP',
        pattern: '{"apps":[{"name":"Discord","exec":"discord"}],"sites":[]}',
        scheduleJson: null,
        breathSeconds: 0,
      ),
      RuleItemDto(
        entityId: 'group_web_mw',
        displayName: 'Web',
        dailyQuotaSeconds: PlatformInt64Util.from(1800),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'GROUP',
        pattern:
            '{"apps":[{"name":"YouTube","exec":"webapp://www.youtube.com/shorts"}],"sites":[]}',
        scheduleJson: '{"days":[1,3]}',
        breathSeconds: 0,
      ),
    ];
    fakeApi.whitelistGroups = [
      WhitelistGroupDto(
        groupId: 'wl_dev',
        displayName: 'Dev',
        items: '{"apps":[{"name":"VS Code","exec":"code"}],"sites":[]}',
        createdAtUtc: PlatformInt64Util.from(0),
      ),
    ];
    fakeApi.installedApps = const [
      InstalledAppDto(
        id: 'firefox',
        name: 'Firefox',
        exec: 'firefox',
        iconName: 'Navegadores',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'steam',
        name: 'Steam',
        exec: 'steam',
        iconName: 'Jogos',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'discord',
        name: 'Discord',
        exec: 'discord',
        iconName: 'Comunicação',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'code',
        name: 'VS Code',
        exec: 'code',
        iconName: 'Desenvolvimento',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'yt_webapp',
        name: 'YouTube PWA',
        exec: 'omarchy-launch-webapp https://youtube.com',
        iconName: 'Internet',
        iconPath: '',
      ),
    ];
    tester.view.physicalSize = const Size(1366, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final wedRule = RuleItemDto(
      entityId: 'group_wed',
      displayName: 'Foco Qua',
      dailyQuotaSeconds: PlatformInt64Util.from(1800),
      isBlockedCompletely: false,
      mode: 'SELF_CONTROL',
      updatedAtUtc: PlatformInt64Util.from(0),
      targetType: 'GROUP',
      pattern: '{"apps":[],"sites":["reddit.com"]}',
      scheduleJson: '{"days":[2,3,4]}',
      breathSeconds: 0,
    );

    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(
        body: AddBlockDialog(
          initialRule: wedRule,
          installedAppsLoader: fakeApi.crateApiSimpleGetInstalledApplications,
        ),
      ),
    ));
    await tester.pumpAndSettle();

    expect(find.text('Discord'), findsNothing, reason: 'All-days group app stays hidden');
    expect(find.text('VS Code'), findsNothing, reason: 'Whitelist app stays hidden');
    expect(find.text('Steam'), findsOneWidget, reason: 'Seg/Qua app appears');
    expect(find.text('YouTube PWA'), findsOneWidget, reason: 'Seg/Qua webapp appears');

    // Selecting Steam in a group that includes Qua must be blocked and mention Qua.
    await tester.tap(find.text('Steam'));
    await tester.pumpAndSettle();
    expect(find.text("Steam já está em 'Jogos' em Qua."), findsOneWidget);
    expect(find.text('0 apps • 1 sites'), findsOneWidget);

    // Selecting YouTube PWA must also be blocked via normalized webapp:youtube.com identity.
    await tester.ensureVisible(find.text('YouTube PWA'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('YouTube PWA'));
    await tester.pumpAndSettle();
    expect(find.text("YouTube PWA já está em 'Web' em Qua."), findsOneWidget);
    expect(find.text('0 apps • 1 sites'), findsOneWidget);

    // Now open a group active only on Ter/Qui ([2, 4]): Steam must be accepted.
    final tueThuRule = RuleItemDto(
      entityId: 'group_tue_thu',
      displayName: 'Foco Ter/Qui',
      dailyQuotaSeconds: PlatformInt64Util.from(1800),
      isBlockedCompletely: false,
      mode: 'SELF_CONTROL',
      updatedAtUtc: PlatformInt64Util.from(0),
      targetType: 'GROUP',
      pattern: '{"apps":[],"sites":[]}',
      scheduleJson: '{"days":[2,4]}',
      breathSeconds: 0,
    );

    BlockConfigResult? saved;
    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(
        body: Builder(
          builder: (context) => ElevatedButton(
            onPressed: () async {
              saved = await AddBlockDialog.show(
                context,
                initialRule: tueThuRule,
                installedAppsLoader: fakeApi.crateApiSimpleGetInstalledApplications,
              );
            },
            child: const Text('Abrir'),
          ),
        ),
      ),
    ));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Abrir'));
    await tester.pumpAndSettle();

    await tester.tap(find.text('Steam'));
    await tester.pumpAndSettle();
    expect(find.text('1 apps • 0 sites'), findsOneWidget);

    // Advance to step 1: toggling Qua must block saving and cite Qua.
    await tester.tap(find.text('Avançar: Tempo de Tela & Regras'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Qua'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Qua'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Salvar Grupo de Foco'));
    await tester.pumpAndSettle();
    expect(saved, isNull);
    expect(find.text("Steam já está em 'Jogos' em Qua."), findsOneWidget);

    // Unselect Qua back to Ter/Qui only -> saving succeeds.
    await tester.ensureVisible(find.text('Qua'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Qua'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Salvar Grupo de Foco'));
    await tester.pumpAndSettle();
    expect(saved, isNotNull);
    expect(saved!.pattern, contains('steam'));
  });

  testWidgets('para cada app selecionavel no dialogo, salvar funciona', (tester) async {
    final prevOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      if (details.exceptionAsString().contains('ListTile background color')) return;
      prevOnError?.call(details);
    };
    addTearDown(() => FlutterError.onError = prevOnError);

    fakeApi.rules = [
      RuleItemDto(
        entityId: 'rule_workdays',
        displayName: 'Foco Dias Uteis',
        dailyQuotaSeconds: PlatformInt64Util.from(3600),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'GROUP',
        pattern:
            '{"apps":[{"name":"Steam","exec":"steam://rungameid/730"},{"name":"Discord Web","exec":"webapp://discord.com"}],"sites":[]}',
        scheduleJson: '{"days":[1,2,3,4,5]}',
        breathSeconds: 0,
      ),
    ];
    fakeApi.whitelistGroups = [
      WhitelistGroupDto(
        groupId: 'wl_dev',
        displayName: 'Dev Tools',
        items: '{"apps":[{"name":"VS Code","exec":"code"}],"sites":[]}',
        createdAtUtc: PlatformInt64Util.from(0),
      ),
    ];
    fakeApi.installedApps = const [
      InstalledAppDto(
        id: 'firefox',
        name: 'Firefox',
        exec: 'firefox',
        iconName: 'Navegadores',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'steam_cs',
        name: 'Counter-Strike 2',
        exec: 'steam://rungameid/730',
        iconName: 'Jogos',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'discord_app',
        name: 'Discord PWA',
        exec: 'omarchy-launch-webapp https://discord.com',
        iconName: 'Comunicação',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'obs',
        name: 'OBS Studio',
        exec: 'obs',
        iconName: 'Mídia',
        iconPath: '',
      ),
    ];

    tester.view.physicalSize = const Size(1366, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final weekendRule = RuleItemDto(
      entityId: 'group_weekend',
      displayName: 'Fim de Semana',
      dailyQuotaSeconds: PlatformInt64Util.from(1800),
      isBlockedCompletely: false,
      mode: 'SELF_CONTROL',
      updatedAtUtc: PlatformInt64Util.from(0),
      targetType: 'GROUP',
      pattern: '{"apps":[],"sites":[]}',
      scheduleJson: '{"days":[6,7]}',
      breathSeconds: 0,
    );

    BlockConfigResult? saved;
    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(
        body: Builder(
          builder: (context) => ElevatedButton(
            onPressed: () async {
              saved = await AddBlockDialog.show(
                context,
                initialRule: weekendRule,
                installedAppsLoader: fakeApi.crateApiSimpleGetInstalledApplications,
              );
            },
            child: const Text('Abrir'),
          ),
        ),
      ),
    ));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Abrir'));
    await tester.pumpAndSettle();

    // Select Counter-Strike 2 (steam://rungameid/730)
    await tester.ensureVisible(find.text('Counter-Strike 2'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Counter-Strike 2'));
    await tester.pumpAndSettle();
    expect(find.text('1 apps • 0 sites'), findsOneWidget);

    // Select Discord PWA (normalized to webapp:discord.com)
    await tester.ensureVisible(find.text('Discord PWA'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Discord PWA'));
    await tester.pumpAndSettle();
    expect(find.text('2 apps • 0 sites'), findsOneWidget);

    // Select Firefox
    await tester.ensureVisible(find.text('Firefox'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Firefox'));
    await tester.pumpAndSettle();
    expect(find.text('3 apps • 0 sites'), findsOneWidget);

    // Advance and save: must succeed since weekends do not overlap with workdays!
    await tester.tap(find.text('Avançar: Tempo de Tela & Regras'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Salvar Grupo de Foco'));
    await tester.pumpAndSettle();

    expect(saved, isNotNull, reason: 'Saving must succeed for selectable apps without day overlap');
    expect(saved!.pattern, contains('steam://rungameid/730'));
    expect(saved!.pattern, contains('omarchy-launch-webapp'));
    expect(saved!.pattern, contains('firefox'));
  });
}
