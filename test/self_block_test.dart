import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/backup.dart';
import 'package:chronos_app/src/rust/api/pomodoro.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/backup_card.dart';
import 'package:chronos_app/widgets/collapsible_section.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

class _SelfBlockFakeApi extends FakeRustLibApi {
  List<InstalledAppDto> customApps = const [];
  List<SiteStatusDto> customSites = const [];
  BackupResult? nextImportResult;

  @override
  Future<InstalledAppsReportDto> crateApiSimpleGetInstalledApplicationsReport() async =>
      InstalledAppsReportDto(apps: customApps, error: null);

  @override
  Future<List<InstalledAppDto>> crateApiSimpleGetInstalledApplications() async =>
      customApps;

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async => customSites;

  @override
  Future<List<WhitelistGroupDto>> crateApiSimpleGetAllWhitelistGroups() async => const [];

  @override
  Future<List<RuleItemDto>> crateApiSimpleGetAllRules() async => const [];

  @override
  Future<PomodoroStateDto> crateApiPomodoroGetPomodoroState() async => PomodoroStateDto(
        phase: 'OFF',
        cycle: 0,
        totalCycles: 4,
        remainingSeconds: PlatformInt64Util.from(0),
        focusMinutes: 25,
        breakMinutes: 5,
      );

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: true,
        useDomainList: true,
        safeSearch: true,
        logAttempts: false,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.5,
        screenThresholdHentai: 0.5,
        screenThresholdSexy: 0.6,
        screenThresholdCombined: 0.7,
        parentalForced: false,
        domainListSize: 0,
      );

  @override
  Future<List<BackupFileDto>> crateApiBackupListBackupFiles() async => [
        BackupFileDto(
          path: '/tmp/chronos-backup-self.json',
          fileName: 'chronos-backup-self.json',
          modifiedUtc: PlatformInt64Util.from(1795200000),
          sizeBytes: PlatformInt64Util.from(1024),
        ),
      ];

  @override
  Future<BackupResult> crateApiBackupImportSettingsFromFile({required String path}) async =>
      nextImportResult ??
      BackupResult(
        success: true,
        message: 'ok',
        path: path,
        rulesCount: PlatformInt64Util.from(1),
        whitelistGroupsCount: PlatformInt64Util.from(0),
        configCount: PlatformInt64Util.from(0),
      );
}

void main() {
  late _SelfBlockFakeApi fakeApi;

  setUpAll(() {
    fakeApi = _SelfBlockFakeApi();
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    appLocale.value = const Locale('pt');
    CollapsibleSectionState.resetSessionState();
  });

  testWidgets('seletor de apps omite o Chronos e mantém semelhantes (chronostimer/firefox)',
      (tester) async {
    fakeApi.customApps = const [
      InstalledAppDto(
        id: 'chronos_app',
        name: 'Chronos',
        exec: '/opt/chronos/chronos_app',
        iconName: 'Sistema',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'com.example.chronos_app.dev',
        name: 'Chronos Dev',
        exec: 'com.example.chronos_app.dev',
        iconName: 'Sistema',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'io.github.danielwu05.chronos',
        name: 'Chronos Android',
        exec: 'io.github.danielwu05.chronos',
        iconName: 'Sistema',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'chronostimer',
        name: 'Chronos Timer',
        exec: 'chronostimer',
        iconName: 'Utilitários',
        iconPath: '',
      ),
      InstalledAppDto(
        id: 'firefox',
        name: 'Firefox',
        exec: 'firefox',
        iconName: 'Navegadores',
        iconPath: '',
      ),
    ];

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
          installedAppsLoader: () async => fakeApi.customApps,
        ),
      ),
    ));
    await tester.pumpAndSettle();

    expect(find.text('Chronos'), findsNothing);
    expect(find.text('Chronos Dev'), findsNothing);
    expect(find.text('Chronos Android'), findsNothing);
    expect(find.text('Chronos Timer'), findsOneWidget);
    expect(find.text('Firefox'), findsOneWidget);
  });

  testWidgets('digitar ou colar alvo do Chronos em Sites/Palavras recusa com aviso e aceita parecidos',
      (tester) async {
    fakeApi.customApps = const [
      InstalledAppDto(
        id: 'firefox',
        name: 'Firefox',
        exec: 'firefox',
        iconName: 'Navegadores',
        iconPath: '',
      ),
    ];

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
          installedAppsLoader: () async => fakeApi.customApps,
        ),
      ),
    ));
    await tester.pumpAndSettle();

    await tester.tap(find.textContaining('Sites'));
    await tester.pumpAndSettle();

    final siteField = find.byWidgetPredicate(
      (w) => w is TextField && (w.decoration?.hintText?.contains('domínio') == true || w.decoration?.prefixIcon != null && w.maxLines == 4),
    );
    final addButton = find.widgetWithText(FilledButton, 'Adicionar');

    for (final bad in [
      '127.0.0.1',
      'localhost:5545',
      'http://127.0.0.1:5545/blocked',
      'chronos_app',
      'Chronos',
      'CHRONOS_APP.EXE',
      r'C:\Program Files\Chronos\chronos_app.exe',
      'com.example.chronos_app',
      'com.example.chronos_app.dev',
    ]) {
      await tester.enterText(siteField, bad);
      await tester.tap(addButton);
      await tester.pumpAndSettle();

      expect(
        find.text('O Chronos não pode bloquear a si mesmo.'),
        findsOneWidget,
        reason: 'Esperava recusa para "$bad"',
      );
      expect(find.text('Sites e Palavras-Chave Adicionados (0):'), findsOneWidget);
    }

    // Semelhantes e sites normais devem ser aceitos
    for (final ok in ['chronostimer', 'chronosphere.exe', 'mychronos']) {
      await tester.enterText(siteField, ok);
      await tester.tap(addButton);
      await tester.pumpAndSettle();
    }
    expect(find.text('Sites e Palavras-Chave Adicionados (3):'), findsOneWidget);
  });

  test('WebBlockServer /api/check nunca bloqueia /blocked, localhost:5545 nem paginas da extensao',
      () async {
    fakeApi.customSites = [
      SiteStatusDto(
        entityId: 'local_rule',
        displayName: 'Local',
        targetType: 'SITE',
        pattern: '127.0.0.1,localhost:5545,http://127.0.0.1:5545/blocked',
        dailyQuotaSeconds: PlatformInt64Util.from(0),
        consumedSeconds: PlatformInt64Util.from(0),
        remainingSeconds: PlatformInt64Util.from(0),
        isBlocked: true,
        emergencyTokensRemaining: PlatformInt64Util.from(0),
        isWeekend: false,
        breathSeconds: 0,
      ),
    ];

    final prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    addTearDown(() => HttpOverrides.global = prevOverrides);

    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final port = WebBlockServer.port;
    addTearDown(() async => WebBlockServer.stop());

    final client = HttpClient();
    addTearDown(client.close);

    for (final target in [
      'http://127.0.0.1:5545/blocked',
      'http://localhost:5545/',
      'http://127.0.0.1:$port/blocked.html',
      'chrome-extension://abcdefghijklmnop/breath.html',
      'moz-extension://1234-5678/popup.html',
    ]) {
      final req = await client.getUrl(
        Uri.parse('http://127.0.0.1:$port/api/check?url=${Uri.encodeQueryComponent(target)}'),
      );
      final resp = await req.close();
      final body = jsonDecode(await resp.transform(utf8.decoder).join()) as Map<String, dynamic>;
      expect(body['blocked'], isFalse, reason: 'Alvo $target nunca pode dar blocked=true');
    }
  });

  testWidgets('BackupCard mostra aviso quando backup importado tinha regra contra o Chronos',
      (tester) async {
    fakeApi.nextImportResult = BackupResult(
      success: true,
      message: 'Backup importado: 1 regra(s). Aviso: O Chronos não pode bloquear a si mesmo.',
      path: '/tmp/chronos-backup-self.json',
      rulesCount: PlatformInt64Util.from(1),
      whitelistGroupsCount: PlatformInt64Util.from(0),
      configCount: PlatformInt64Util.from(0),
    );

    await tester.pumpWidget(MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: const Scaffold(body: SingleChildScrollView(child: BackupCard())),
    ));
    await tester.pumpAndSettle();

    await tester.tap(find.widgetWithText(OutlinedButton, tr.importarConfiguracoes));
    await tester.pumpAndSettle();
    await tester.tap(
      find.descendant(
        of: find.byType(AlertDialog),
        matching: find.widgetWithText(FilledButton, tr.importarConfiguracoes),
      ),
    );
    await tester.pumpAndSettle();

    expect(
      find.textContaining('O Chronos não pode bloquear a si mesmo.'),
      findsOneWidget,
    );
  });
}
