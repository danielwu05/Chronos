import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/locked_time_format.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/backup.dart';
import 'package:chronos_app/src/rust/api/people.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/adult_filter_card.dart';
import 'package:chronos_app/widgets/backup_card.dart';
import 'package:chronos_app/widgets/cloud_sync_card.dart';
import 'package:chronos_app/widgets/collapsible_section.dart';
import 'package:chronos_app/widgets/family_alerts_section.dart';
import 'package:chronos_app/widgets/family_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _E9aFakeApi extends FakeRustLibApi {
  List<BackupFileDto> backupFiles = const [];
  List<AdultAttemptDto> adultAttempts = const [];
  List<ChildDeviceOverviewDto> childrenOverview = const [];
  int nowUtc = 1796940000;

  @override
  Future<FamilyPeopleDto> crateApiPeopleGetFamilyPeople() async => FamilyPeopleDto(
        people: const [],
        unassigned: [
          for (final c in childrenOverview)
            FamilyPersonDeviceDto(
              deviceId: c.deviceId,
              name: c.displayName,
              platform: c.platform,
              kind: 'phone',
              lastSeenUtc: c.lastSeenUtc,
              disconnected: false,
              todaySeconds: PlatformInt64Util.from(0),
            ),
        ],
        guardians: const [],
        error: null,
      );

  @override
  Future<List<BackupFileDto>> crateApiBackupListBackupFiles() async => backupFiles;

  @override
  List<AdultAttemptDto> crateApiAdultGetAdultAttempts({required int limit}) =>
      adultAttempts;

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: true,
        useDomainList: true,
        safeSearch: true,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 1000,
      );

  @override
  Future<OnboardingStateDto> crateApiSimpleGetOnboardingState() async =>
      const OnboardingStateDto(
        isOnboarded: true,
        appMode: 'PARENTAL',
        deviceRole: 'PARENT',
        deviceId: 'DEV-LOCAL',
        pairingCode: '1234-5678',
        isPaired: true,
        pairingPayloadQr: '',
      );

  @override
  Future<SyncStatusDto> crateApiSyncGetSyncStatus() async => SyncStatusDto(
        deviceId: 'DEV-LOCAL',
        appMode: 'PARENTAL',
        deviceRole: 'PARENT',
        isPaired: true,
        syncPort: 5548,
        serverListening: true,
        localAddresses: const ['192.168.1.10:5548'],
        lastSyncUtc: PlatformInt64Util.from(nowUtc),
        keyEpoch: BigInt.one,
        pairedDevices: const [],
        discoveredPeers: const [],
      );

  @override
  Future<List<ChildDeviceOverviewDto>> crateApiSyncGetFamilyChildrenOverview() async =>
      childrenOverview;
}

Widget _wrap(Widget child) => MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: Scaffold(body: SingleChildScrollView(child: child)),
    );

CloudStatusDto _cloudStatus(int lastSyncUtc) => CloudStatusDto(
      connected: true,
      provider: 'webdav',
      providerName: 'WebDAV',
      label: 'nuvem.exemplo.com',
      lastSyncUtc: PlatformInt64Util.from(lastSyncUtc),
      lastError: null,
      lastWarnings: const [],
      tamperCount: 0,
      lastTamperUtc: PlatformInt64Util.from(0),
      providers: const [
        CloudProviderDto(id: 'webdav', name: 'WebDAV', available: true),
      ],
      managedByGuardian: false,
      disconnectBlockReason: null,
    );

void main() {
  final fake = _E9aFakeApi();
  final recordedFmts = <String>[];

  setUpAll(() {
    RustLib.initMock(api: fake);
  });

  setUp(() {
    CollapsibleSectionState.resetSessionState();
    appLocale.value = const Locale('pt');
    recordedFmts.clear();
    fake.backupFiles = const [];
    fake.adultAttempts = const [];
    fake.childrenOverview = const [];
    debugFormatLockedTsOverride = (utcSecs, fmt) {
      recordedFmts.add(fmt);
      return 'TRAVADO';
    };
  });

  tearDown(() {
    debugFormatLockedTsOverride = null;
  });

  testWidgets('BackupCard usa formatLockedTs (%d/%m/%Y %H:%M) e exibe 0 B',
      (tester) async {
    fake.backupFiles = [
      BackupFileDto(
        path: '/tmp/backups/bk-0.json',
        fileName: 'bk-0.json',
        modifiedUtc: PlatformInt64Util.from(1796772720),
        sizeBytes: PlatformInt64Util.from(0),
      ),
    ];

    await tester.pumpWidget(_wrap(const BackupCard()));
    await tester.pumpAndSettle();

    expect(find.text('TRAVADO · 0 B'), findsOneWidget);
    expect(recordedFmts, contains('%d/%m/%Y %H:%M'));
  });

  testWidgets('CloudSyncCard usa formatLockedTs (%d/%m %H:%M) quando utc > 0',
      (tester) async {
    await tester.pumpWidget(_wrap(CloudSyncCard(
      forceExpanded: true,
      getStatusFn: () async => _cloudStatus(1796772720),
    )));
    await tester.pumpAndSettle();

    expect(find.textContaining('TRAVADO'), findsOneWidget);
    expect(recordedFmts, contains('%d/%m %H:%M'));
  });

  testWidgets('CloudSyncCard mantem "nunca" quando utc == 0', (tester) async {
    await tester.pumpWidget(_wrap(CloudSyncCard(
      forceExpanded: true,
      getStatusFn: () async => _cloudStatus(0),
    )));
    await tester.pumpAndSettle();

    expect(find.textContaining('ainda não sincronizou'), findsOneWidget);
    expect(find.textContaining('TRAVADO'), findsNothing);
    expect(recordedFmts, isEmpty);
  });

  testWidgets('FamilyAlertsSection usa formatLockedTs (%d/%m %H:%M)',
      (tester) async {
    await tester.pumpWidget(_wrap(FamilyAlertsSection(
      loadOverride: () async => [
        ParentalAlertDto(
          deviceId: 'DEV-CHILD',
          deviceName: 'Tablet',
          atUtc: PlatformInt64Util.from(1796772720),
          receivedAtUtc: PlatformInt64Util.from(1796772720),
          kind: 'service_stopped',
          title: 'Chronos parado',
          detail: 'detalhe',
          unread: true,
        ),
      ],
    )));
    await tester.pumpAndSettle();

    expect(find.textContaining('TRAVADO'), findsOneWidget);
    expect(recordedFmts, contains('%d/%m %H:%M'));
  });

  // M3: a linha do aparelho só mostra tempo relativo ("Visto há 3 d" / "há 2 h"): nenhuma data no fuso do sistema.
  testWidgets('FamilyView mostra "visto há" relativo (>1 dia em dias, <1 dia em horas), sem data do sistema',
      (tester) async {
    final nowSecs = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
    fake.childrenOverview = [
      ChildDeviceOverviewDto(
        appVersion: '',
        needsUpdate: false,
        deviceId: 'DEV-OLD',
        displayName: 'Tablet Antigo',
        platform: 'android',
        peerAddr: '127.0.0.1:5548',
        lastSeenUtc: PlatformInt64Util.from(nowSecs - 3 * 86400),
        lastSyncStatus: 'ok',
        todayAttemptsCount: PlatformInt64Util.from(0),
        rulesUsage: const [],
      ),
      ChildDeviceOverviewDto(
        appVersion: '',
        needsUpdate: false,
        deviceId: 'DEV-RECENT',
        displayName: 'Celular Recente',
        platform: 'android',
        peerAddr: '127.0.0.1:5549',
        lastSeenUtc: PlatformInt64Util.from(nowSecs - 2 * 3600),
        lastSyncStatus: 'ok',
        todayAttemptsCount: PlatformInt64Util.from(0),
        rulesUsage: const [],
      ),
    ];

    await tester.pumpWidget(_wrap(const SizedBox(
      width: 900,
      height: 1200,
      child: FamilyView(isAndroidOverride: false),
    )));
    await tester.pumpAndSettle();

    expect(find.textContaining(tr.vistoHa('3 d'), findRichText: true), findsOneWidget);
    expect(find.textContaining(tr.vistoHa('2 h'), findRichText: true), findsOneWidget);
    // nada de data absoluta (que sairia no fuso do sistema)
    expect(find.textContaining(RegExp(r'\d{2}/\d{2} \d{2}:\d{2}'), findRichText: true), findsNothing);
  });

  testWidgets('AdultFilterCard e dialogo de historico usam formatLockedTs',
      (tester) async {
    final nowSecs = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
    fake.adultAttempts = [
      AdultAttemptDto(
        site: 'example.com',
        atUtc: PlatformInt64Util.from(nowSecs - 60),
        method: 'domain',
      ),
    ];

    await tester.pumpWidget(_wrap(const AdultFilterCard(forceExpanded: true)));
    await tester.pumpAndSettle();

    expect(find.text('TRAVADO — example.com'), findsOneWidget);
    expect(recordedFmts, contains('%d/%m %H:%M'));

    recordedFmts.clear();
    final histBtn = find.text('Ver histórico completo');
    await tester.ensureVisible(histBtn);
    await tester.tap(histBtn);
    await tester.pumpAndSettle();

    expect(find.textContaining('TRAVADO • '), findsOneWidget);
    expect(recordedFmts, contains('%d/%m/%Y %H:%M'));
  });

  test('WebBlockServer._formatLocalHhmm usa formatLockedTs (%H:%M) e utc 0 sem erro',
      () {
    expect(WebBlockServer.formatLocalHhmmForTest(1796772720), 'TRAVADO');
    expect(recordedFmts, contains('%H:%M'));

    debugFormatLockedTsOverride = null;
    final fallback = WebBlockServer.formatLocalHhmmForTest(0);
    expect(fallback, matches(RegExp(r'^\d{2}:\d{2}$')));
  });
}
