import 'dart:io';

import 'package:chronos_app/main.dart';
import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/screens/onboarding_screen.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:chronos_app/src/rust/api/holidays.dart';
import 'package:chronos_app/src/rust/api/people.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/db_test_panel.dart';
import 'package:chronos_app/widgets/family_view.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _S2FakeApi extends FakeRustLibApi {
  String mode = 'PARENTAL';
  String role = 'PARENT';
  bool paired = false;
  String? lastPairCode;
  String? lastPairAddr;
  String? lastGuardianPass;
  String? updatedAddrDeviceId;
  String? updatedAddrValue;
  String? unpairedDeviceId;
  int syncNowCount = 0;
  int saveOnboardingCount = 0;
  Map<String, List<InstalledAppDto>> childInstalledAppsByDevice = {
    'DEV-FILHO-1': const [
      InstalledAppDto(
        id: 'com.child.game',
        name: 'Jogo do Filho',
        exec: 'com.child.game',
        iconName: '',
        iconPath: '',
      ),
    ],
  };

  @override
  Future<List<InstalledAppDto>> crateApiSyncGetChildInstalledApps({
    required String deviceId,
  }) async =>
      childInstalledAppsByDevice[deviceId] ?? const [];

  List<FamilyDeviceGroupDto> deviceGroups = const [];

  @override
  Future<List<FamilyDeviceGroupDto>> crateApiSyncGetFamilyDeviceGroups() async => deviceGroups;

  // MULTI M3 (D3): filhos pareados começam "sem pessoa"; quem saiu do parental fica revogado.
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
              disconnected: c.lastSyncStatus == 'left_parental',
              todaySeconds: PlatformInt64Util.from(0),
            ),
        ],
        guardians: const [],
        error: null,
      );

  List<ChildDeviceOverviewDto> childrenOverview = [
    ChildDeviceOverviewDto(
      appVersion: '',
      needsUpdate: false,
      deviceId: 'DEV-FILHO-1',
      displayName: 'Celular do João',
      platform: 'android',
      peerAddr: '127.0.0.1:5548',
      lastSeenUtc: PlatformInt64Util.from(1795800000),
      lastSyncStatus: 'ok',
      todayAttemptsCount: PlatformInt64Util.from(3),
      rulesUsage: [
        ChildRuleUsageDto(
          entityId: 'yt',
          displayName: 'YouTube',
          targetType: 'SITE',
          dailyQuotaSeconds: PlatformInt64Util.from(1800),
          consumedTodaySeconds: PlatformInt64Util.from(600),
          isBlockedCompletely: false,
          updatedAtUtc: PlatformInt64Util.from(1795800000),
        ),
      ],
    ),
  ];

  @override
  Future<OnboardingStateDto> crateApiSimpleGetOnboardingState() async {
    return OnboardingStateDto(
      isOnboarded: true,
      appMode: mode,
      deviceRole: role,
      deviceId: 'DEV-LOCAL',
      pairingCode: '1234-5678',
      isPaired: paired,
      pairingPayloadQr: '',
    );
  }

  @override
  Future<SyncStatusDto> crateApiSyncGetSyncStatus() async {
    return SyncStatusDto(
      deviceId: 'DEV-LOCAL',
      appMode: mode,
      deviceRole: role,
      isPaired: paired,
      syncPort: 5548,
      serverListening: true,
      localAddresses: const ['192.168.1.10:5548'],
      lastSyncUtc: PlatformInt64Util.from(1795800000),
      keyEpoch: BigInt.from(paired ? 1 : 0),
      pairedDevices: paired
          ? [
              PairedDeviceDto(
                deviceId: role == 'PARENT' ? 'DEV-FILHO-1' : 'DEV-PAI-1',
                displayName: role == 'PARENT' ? 'Celular do João' : 'PC do Pai',
                role: role == 'PARENT' ? 'CHILD' : 'PARENT',
                platform: role == 'PARENT' ? 'android' : 'linux',
                peerAddr: '127.0.0.1:5548',
                pairedAtUtc: PlatformInt64Util.from(1795800000),
                lastSeenUtc: PlatformInt64Util.from(1795800000),
                lastSeqApplied: BigInt.one,
                lastSyncStatus: 'ok',
              ),
            ]
          : const [],
      discoveredPeers: [
        DiscoveredPeerDto(
          deviceId: 'DEV-FILHO-1',
          displayName: 'Celular do João',
          role: 'CHILD',
          platform: 'android',
          addresses: const ['192.168.1.25:5548'],
          lastSeenUtc: PlatformInt64Util.from(1795800000),
        ),
      ],
    );
  }

  @override
  Future<ActionFeedback> crateApiSyncPairWithChild({
    required String qrOrCode,
    String? manualAddress,
    required String guardianPassword,
  }) async {
    lastPairCode = qrOrCode;
    lastPairAddr = manualAddress;
    lastGuardianPass = guardianPassword;
    if (qrOrCode == '0000-0000') {
      return const ActionFeedback(success: false, message: 'Código de pareamento incorreto.');
    }
    paired = true;
    return const ActionFeedback(success: true, message: 'Pareado com Celular do João!');
  }

  @override
  Future<ActionFeedback> crateApiSimpleSaveOnboardingChoice({
    required String appMode,
    required String deviceRole,
    String? pairingSecret,
  }) async {
    saveOnboardingCount++;
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<List<ChildDeviceOverviewDto>>
      crateApiSyncGetFamilyChildrenOverview() async => childrenOverview;

  @override
  Future<ActionFeedback> crateApiSyncSyncNow() async {
    syncNowCount++;
    return const ActionFeedback(
      success: true,
      message: 'Sincronizado com 1 dispositivo(s).',
    );
  }

  @override
  Future<ActionFeedback> crateApiSyncUpdatePairedDeviceAddress({
    required String deviceId,
    required String address,
  }) async {
    updatedAddrDeviceId = deviceId;
    updatedAddrValue = address;
    return const ActionFeedback(success: true, message: 'Endereço atualizado.');
  }

  @override
  Future<ActionFeedback> crateApiSyncUnpairDevice({
    required String deviceId,
    String? guardianPassword,
  }) async {
    unpairedDeviceId = deviceId;
    childrenOverview = const [];
    paired = false;
    return const ActionFeedback(success: true, message: 'Despareado.');
  }

  @override
  Future<List<String>> crateApiSyncGetGuardianManagedRuleIds() async =>
      const ['youtube.com'];

  @override
  Future<List<WhitelistGroupDto>> crateApiSimpleGetAllWhitelistGroups() async =>
      const [];

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async =>
      const AntiCheatStateDto(
        isActive: false,
        mode: 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      );

  @override
  List<ConflictDto> crateApiSimpleGetConflicts() => const [];

  @override
  List<HolidayQuotaDto> crateApiHolidaysGetHolidayQuotas() => const [];
}

Widget _wrap(Widget child) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
    home: Scaffold(body: child),
  );
}

Widget _wrapHome(Widget child) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
    home: child,
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final fakeApi = _S2FakeApi();

  setUpAll(() {
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    PlatformServices.setTestOverride(
      LinuxPlatformServices(
        processRunner: (_, _) async => ProcessResult(0, 1, '', ''),
      ),
    );
    homeTabNotifier.value = 0;
    ChronosProfile.isDevOverride = null;
    setAppLanguageCode('pt-BR');
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(
      const MethodChannel(AndroidPlatformServices.channelName),
      (call) async {
        if (call.method == 'getPermissionsStatus') return <String, bool>{};
        if (call.method == 'isDeviceOwnerApp') return false;
        if (call.method == 'syncParentalDeviceOwnerPolicies') return false;
        return null;
      },
    );
    fakeApi.mode = 'PARENTAL';
    fakeApi.role = 'PARENT';
    fakeApi.paired = false;
    fakeApi.lastPairCode = null;
    fakeApi.lastPairAddr = null;
    fakeApi.lastGuardianPass = null;
    fakeApi.updatedAddrDeviceId = null;
    fakeApi.updatedAddrValue = null;
    fakeApi.unpairedDeviceId = null;
    fakeApi.syncNowCount = 0;
    fakeApi.saveOnboardingCount = 0;
    fakeApi.rules = null;
  });

  tearDown(() {
    PlatformServices.setTestOverride(null);
    homeTabNotifier.value = 0;
    ChronosProfile.isDevOverride = null;
  });

  testWidgets('Onboarding Pai exige senha do responsável + pareamento real, oculta card de navegador e mostra câmera no Android', (tester) async {
    tester.view.physicalSize = const Size(500, 1200);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var completed = false;
    await tester.pumpWidget(
      _wrap(
        OnboardingScreen(
          isAndroidOverride: true,
          onOnboardingCompleted: () => completed = true,
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.ensureVisible(find.text(tr.configurarControleParental));
    await tester.tap(find.text(tr.configurarControleParental));
    await tester.pumpAndSettle();

    await tester.ensureVisible(find.text(tr.configurarComoDispositivoPai));
    await tester.tap(find.text(tr.configurarComoDispositivoPai));
    await tester.pumpAndSettle();

    // P-9: Pai não vê card de extensão de navegador e vê botão da câmera no Android (P-6)
    expect(find.text(tr.protecaoObrigatoriaEmTodosOsNavegadores), findsNothing);
    expect(find.byKey(const Key('parent_scan_qr_camera_btn')), findsOneWidget);

    // P-4: botão de concluir bloqueado enquanto não parear
    final finishBtnBefore = tester.widget<FilledButton>(
      find.byKey(const Key('parental_pairing_finish_btn')),
    );
    expect(finishBtnBefore.onPressed, isNull);

    // Preenche senha do responsável, vai para aba PIN/Código e envia código + endereço manual
    await tester.enterText(
      find.byKey(const Key('parent_guardian_password_field')),
      'SenhaResponsavel1',
    );
    await tester.enterText(
      find.byKey(const Key('parent_guardian_confirm_field')),
      'SenhaResponsavel1',
    );
    await tester.tap(find.text(tr.viaSenhaPin));
    await tester.pumpAndSettle();

    await tester.enterText(
      find.byKey(const Key('parent_pin_input_field')),
      '1234-5678',
    );
    await tester.enterText(
      find.byKey(const Key('parent_pin_manual_addr_field')),
      '127.0.0.1:5548',
    );
    await tester.ensureVisible(find.byKey(const Key('parent_pair_pin_submit_btn')));
    await tester.tap(find.byKey(const Key('parent_pair_pin_submit_btn')));
    await tester.pumpAndSettle();

    expect(fakeApi.lastPairCode, '1234-5678');
    expect(fakeApi.lastPairAddr, '127.0.0.1:5548');
    expect(fakeApi.lastGuardianPass, 'SenhaResponsavel1');

    final finishBtnAfter = tester.widget<FilledButton>(
      find.byKey(const Key('parental_pairing_finish_btn')),
    );
    expect(finishBtnAfter.onPressed, isNotNull);

    await tester.ensureVisible(find.byKey(const Key('parental_pairing_finish_btn')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('parental_pairing_finish_btn')));
    await tester.pumpAndSettle();
    expect(fakeApi.saveOnboardingCount, 1);
    expect(completed, isTrue);

    // P-7: voltar de Pai e entrar em Filho limpa mensagem verde de pareamento
    await tester.ensureVisible(find.byIcon(Icons.arrow_back));
    await tester.tap(find.byIcon(Icons.arrow_back));
    await tester.pumpAndSettle();
    fakeApi.paired = false;
    await tester.ensureVisible(find.text(tr.configurarComoDispositivoFilho));
    await tester.tap(find.text(tr.configurarComoDispositivoFilho));
    await tester.pumpAndSettle();
    expect(find.text('Pareado com Celular do João!'), findsNothing);
    final childFinishBtn = tester.widget<FilledButton>(
      find.byKey(const Key('parental_pairing_finish_btn')),
    );
    expect(childFinishBtn.onPressed, isNull);
  });

  testWidgets('RulesView no Filho marca regra do responsável e bloqueia exclusão', (tester) async {
    tester.view.physicalSize = const Size(1000, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    fakeApi.mode = 'PARENTAL';
    fakeApi.role = 'CHILD';

    await tester.pumpWidget(
      _wrap(
        RulesView(
          activeEntityId: 'auto',
          onSelectEntity: (_) {},
          onRulesUpdated: () {},
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.byKey(const Key('guardian_badge_youtube.com')), findsOneWidget);
    expect(find.text(tr.definidaPeloResponsavel), findsOneWidget);
    expect(find.byKey(const Key('rule_delete_youtube.com')), findsNothing);
    // Regra local não gerenciada pelo responsável (steam) continua com botão de remoção
    expect(find.byKey(const Key('rule_delete_steam')), findsOneWidget);
  });

  testWidgets('PGJ-4: FamilyView mostra os aparelhos do filho, inclusive o pendente que ainda não entrou', (tester) async {
    tester.view.physicalSize = const Size(900, 1600);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    fakeApi.paired = true;
    addTearDown(() => fakeApi.deviceGroups = const []);
    FamilyDeviceRowDto row(String id, String name, String state) => FamilyDeviceRowDto(
          deviceId: id,
          name: name,
          platform: 'android',
          kind: '',
          state: state,
          online: false,
          lastSeenUtc: PlatformInt64Util.from(0),
          invitedAtUtc: PlatformInt64Util.from(0),
          appVersion: '',
          needsUpdate: false,
        );
    fakeApi.deviceGroups = [
      FamilyDeviceGroupDto(groupId: 'DEV-FILHO-1', devices: [
        row('DEV-FILHO-1', 'Celular do João', 'joined'),
        row('DEV-FILHO-2', 'Tablet do João', 'pending'),
      ]),
    ];
    await tester.pumpWidget(_wrap(const FamilyView()));
    await tester.pumpAndSettle();
    // M3: o pendente aparece em "Aparelhos sem pessoa" (o painel antigo saiu)
    expect(find.byKey(const Key('family_unassigned_section')), findsOneWidget);
    expect(find.byKey(const Key('family_device_DEV-FILHO-2')), findsOneWidget);
    expect(find.textContaining('Aguardando o aparelho ficar online', findRichText: true), findsOneWidget);
  });

  testWidgets('VERSION-COMPAT: FamilyView mostra a versão do filho e pede atualização quando está atrás', (tester) async {
    tester.view.physicalSize = const Size(900, 1000);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    fakeApi.paired = true;
    final saved = fakeApi.childrenOverview;
    addTearDown(() => fakeApi.childrenOverview = saved);
    final c = saved.first;
    fakeApi.childrenOverview = [
      ChildDeviceOverviewDto(
        appVersion: '1.3.0',
        needsUpdate: true,
        deviceId: c.deviceId,
        displayName: c.displayName,
        platform: c.platform,
        peerAddr: c.peerAddr,
        lastSeenUtc: c.lastSeenUtc,
        lastSyncStatus: c.lastSyncStatus,
        todayAttemptsCount: c.todayAttemptsCount,
        rulesUsage: c.rulesUsage,
      ),
    ];
    await tester.pumpWidget(_wrap(const FamilyView()));
    await tester.pumpAndSettle();
    expect(find.text('v1.3.0'), findsOneWidget);
    expect(find.byKey(Key('device_needs_update_${c.deviceId}')), findsOneWidget);
  });

  testWidgets('FamilyView exibe filhos, uso de hoje, sincroniza, edita endereço manual e despareia', (tester) async {
    tester.view.physicalSize = const Size(900, 1000);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    fakeApi.paired = true;

    await tester.pumpWidget(_wrap(const FamilyView()));
    await tester.pumpAndSettle();

    expect(find.text('Celular do João'), findsOneWidget);
    // M3: "tipo · plataforma · visto" na linha do aparelho; o uso por regra mudou para a tela da pessoa
    expect(find.textContaining('Android', findRichText: true), findsOneWidget);
    expect(find.text(tr.tentativasHoje(3)), findsOneWidget);

    await tester.tap(find.byKey(const Key('family_sync_now_btn')));
    await tester.pumpAndSettle();
    expect(fakeApi.syncNowCount, 1);

    await tester.tap(find.byKey(const Key('family_edit_addr_btn_DEV-FILHO-1')));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byKey(const Key('family_edit_addr_field_DEV-FILHO-1')),
      '10.0.2.2:5548',
    );
    await tester.tap(find.byKey(const Key('family_edit_addr_save_DEV-FILHO-1')));
    await tester.pumpAndSettle();
    expect(fakeApi.updatedAddrDeviceId, 'DEV-FILHO-1');
    expect(fakeApi.updatedAddrValue, '10.0.2.2:5548');

    await tester.tap(find.byKey(const Key('family_unpair_btn_DEV-FILHO-1')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('family_confirm_unpair_DEV-FILHO-1')));
    await tester.pumpAndSettle();
    expect(fakeApi.unpairedDeviceId, 'DEV-FILHO-1');
    expect(find.byKey(const Key('family_unassigned_DEV-FILHO-1')), findsNothing);
    expect(find.byKey(const Key('family_people_empty')), findsOneWidget);
  });

  testWidgets('Aba Família só aparece com PARENTAL+PARENT e devTabIndex é ajustado nos dois casos', (tester) async {
    tester.view.physicalSize = const Size(1280, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    ChronosProfile.isDevOverride = true;

    // 1. PARENTAL + PARENT: Família aparece e abre; devTabIndex == 6
    homeTabNotifier.value = 0;
    await tester.pumpWidget(
      _wrapHome(
        HomeScreen(
          isDbReady: true,
          onboardingState: const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'PARENTAL',
            deviceRole: 'PARENT',
            deviceId: 'DEV-PAI',
            pairingCode: '1234-5678',
            isPaired: true,
            pairingPayloadQr: '',
          ),
          onResetOnboarding: () {},
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    expect(find.text(tr.familiaTitulo), findsWidgets);
    expect(find.byType(FamilyView), findsNothing);

    // Abre a aba Família
    await tester.tap(find.text(tr.familiaTitulo).first);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(homeTabNotifier.value, 4);
    expect(find.byType(FamilyView), findsOneWidget);

    // Índice do painel dev deve ser 6 (4 base + 1 família + 1 quarentena)
    final devPanelParent = tester
        .widgetList<DbTestPanel>(find.byType(DbTestPanel, skipOffstage: false))
        .firstWhere((p) => p.devTabIndex != null);
    expect(devPanelParent.devTabIndex, 6);

    await tester.ensureVisible(find.text(tr.sqliteTestes).first);
    await tester.tap(find.text(tr.sqliteTestes).first);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(homeTabNotifier.value, 6);
    expect(
      tester
          .widgetList<DbTestPanel>(find.byType(DbTestPanel))
          .any((p) => p.devTabIndex == 6),
      isTrue,
    );

    // 2. PARENTAL + CHILD: Família NÃO aparece; Quarentena aparece; devTabIndex == 5
    homeTabNotifier.value = 0;
    await tester.pumpWidget(
      _wrapHome(
        HomeScreen(
          isDbReady: true,
          onboardingState: const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'PARENTAL',
            deviceRole: 'CHILD',
            deviceId: 'DEV-FILHO',
            pairingCode: '1234-5678',
            isPaired: true,
            pairingPayloadQr: '',
          ),
          onResetOnboarding: () {},
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    expect(find.text(tr.familiaTitulo), findsNothing);
    expect(find.byType(FamilyView), findsNothing);
    expect(find.text(tr.quarentena), findsWidgets);

    final devPanelChild = tester
        .widgetList<DbTestPanel>(find.byType(DbTestPanel, skipOffstage: false))
        .firstWhere((p) => p.devTabIndex != null);
    expect(devPanelChild.devTabIndex, 5);

    await tester.ensureVisible(find.text(tr.sqliteTestes).first);
    await tester.tap(find.text(tr.sqliteTestes).first);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(homeTabNotifier.value, 5);
    expect(
      tester
          .widgetList<DbTestPanel>(find.byType(DbTestPanel))
          .any((p) => p.devTabIndex == 5),
      isTrue,
    );

    // 3. SOLO (SELF_CONTROL): Família e Quarentena NÃO aparecem; "Meus aparelhos" (MULTI) aparece; devTabIndex == 5
    homeTabNotifier.value = 0;
    await tester.pumpWidget(
      _wrapHome(
        HomeScreen(
          isDbReady: true,
          onboardingState: const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'SELF_CONTROL',
            deviceRole: 'NONE',
            deviceId: 'DEV-SOLO',
            pairingCode: '1234-5678',
            isPaired: false,
            pairingPayloadQr: '',
          ),
          onResetOnboarding: () {},
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    expect(find.text(tr.familiaTitulo), findsNothing);
    expect(find.byType(FamilyView), findsNothing);
    expect(find.text(tr.quarentena), findsNothing);
    expect(find.text(tr.meusAparelhosTitulo), findsWidgets);

    final devPanelSolo = tester
        .widgetList<DbTestPanel>(find.byType(DbTestPanel, skipOffstage: false))
        .firstWhere((p) => p.devTabIndex != null);
    expect(devPanelSolo.devTabIndex, 5);

    await tester.ensureVisible(find.text(tr.sqliteTestes).first);
    await tester.tap(find.text(tr.sqliteTestes).first);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(homeTabNotifier.value, 5);
    expect(
      tester
          .widgetList<DbTestPanel>(find.byType(DbTestPanel))
          .any((p) => p.devTabIndex == 5),
      isTrue,
    );

    await tester.tap(find.text(tr.sqliteTestes).first);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(homeTabNotifier.value, 5);
  });

  testWidgets('S2-3: RulesView recarrega quando evento externo de sync altera regras', (tester) async {
    tester.view.physicalSize = const Size(1000, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    fakeApi.mode = 'PARENTAL';
    fakeApi.role = 'CHILD';
    fakeApi.rules = const [];

    await tester.pumpWidget(
      _wrap(
        RulesView(
          activeEntityId: 'auto',
          onSelectEntity: (_) {},
          onRulesUpdated: () {},
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('YouTube Parental'), findsNothing);

    // Simula chegada de regra remota pelo sync
    fakeApi.rules = const [
      RuleItemDto(
        entityId: 'yt_parental',
        displayName: 'YouTube Parental',
        dailyQuotaSeconds: 0,
        isBlockedCompletely: true,
        mode: 'PARENTAL',
        ratchetLockedUntilUtc: null,
        updatedAtUtc: 1795800000,
        targetType: 'SITE',
        pattern: 'youtube.com',
        weekendQuotaSeconds: null,
        scheduleJson: null,
        breathSeconds: 0,
      ),
    ];
    ChronosDaemonEvents.instance.notifyExternalChange();
    await tester.pumpAndSettle();

    expect(find.text('YouTube Parental'), findsOneWidget);
  });

  testWidgets('S2-9, S2-7 e S2-2: FamilyView filtra regras parentais, mostra aviso de saída do filho e lista apps do filho na nova regra', (tester) async {
    tester.view.physicalSize = const Size(1000, 1000);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    fakeApi.paired = true;
    fakeApi.rules = const [
      RuleItemDto(
        entityId: 'personal_1',
        displayName: 'Minha Regra Pessoal',
        dailyQuotaSeconds: 1800,
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        ratchetLockedUntilUtc: null,
        updatedAtUtc: 1795800000,
        targetType: 'SITE',
        pattern: 'reddit.com',
        weekendQuotaSeconds: null,
        scheduleJson: null,
        breathSeconds: 0,
      ),
      RuleItemDto(
        entityId: 'parental_1',
        displayName: 'Regra Parental Ativa',
        dailyQuotaSeconds: 0,
        isBlockedCompletely: true,
        mode: 'PARENTAL',
        ratchetLockedUntilUtc: null,
        updatedAtUtc: 1795800000,
        targetType: 'SITE',
        pattern: 'youtube.com',
        weekendQuotaSeconds: null,
        scheduleJson: null,
        breathSeconds: 0,
      ),
    ];
    fakeApi.childrenOverview = [
      ChildDeviceOverviewDto(
        appVersion: '',
        needsUpdate: false,
        deviceId: 'DEV-FILHO-1',
        displayName: 'Celular do João',
        platform: 'android',
        peerAddr: '127.0.0.1:5548',
        lastSeenUtc: PlatformInt64Util.from(1795800000),
        lastSyncStatus: 'ok',
        todayAttemptsCount: PlatformInt64Util.from(1),
        rulesUsage: const [],
      ),
      ChildDeviceOverviewDto(
        appVersion: '',
        needsUpdate: false,
        deviceId: 'DEV-FILHO-2',
        displayName: 'Tablet da Maria',
        platform: 'android',
        peerAddr: '127.0.0.1:5548',
        lastSeenUtc: PlatformInt64Util.from(1795800000),
        lastSyncStatus: 'left_parental',
        lastError: 'Este dispositivo saiu do modo parental.',
        todayAttemptsCount: PlatformInt64Util.from(0),
        rulesUsage: const [],
      ),
    ];

    // S4: alertas + relatório deixam a lista mais alta; tela alta para tudo ficar construído.
    tester.view.physicalSize = const Size(1200, 3000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(_wrap(const FamilyView()));
    await tester.pumpAndSettle();

    // S2-9: regra pessoal não aparece em Regras parentais
    expect(find.text('Minha Regra Pessoal'), findsNothing);
    expect(find.text('Regra Parental Ativa'), findsOneWidget);

    // S2-7: banner de saída do modo parental no filho que saiu
    expect(find.byKey(const Key('family_left_parental_banner_DEV-FILHO-2')), findsOneWidget);
    expect(find.text(tr.filhoSaiuDoModoParental), findsOneWidget);

    // S2-2: seletor de filho ativo e lista apps do filho ao abrir Nova regra parental
    expect(find.byKey(const Key('family_child_apps_selector')), findsOneWidget);
    await tester.ensureVisible(find.byKey(const Key('family_add_rule_btn')));
    await tester.tap(find.byKey(const Key('family_add_rule_btn')));
    await tester.pumpAndSettle();

    expect(find.text('Jogo do Filho'), findsOneWidget);
    expect(find.text('Steam'), findsNothing);
  });

  testWidgets('S2-14: Abas QR e PIN no onboarding mantêm campos independentes e priorizam endereço manual', (tester) async {
    tester.view.physicalSize = const Size(500, 1200);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(
      _wrap(
        OnboardingScreen(
          isAndroidOverride: false,
          onOnboardingCompleted: () {},
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.ensureVisible(find.text(tr.configurarControleParental));
    await tester.tap(find.text(tr.configurarControleParental));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text(tr.configurarComoDispositivoPai));
    await tester.tap(find.text(tr.configurarComoDispositivoPai));
    await tester.pumpAndSettle();

    await tester.enterText(
      find.byKey(const Key('parent_guardian_password_field')),
      'SenhaResponsavel1',
    );
    await tester.enterText(
      find.byKey(const Key('parent_guardian_confirm_field')),
      'SenhaResponsavel1',
    );
    await tester.enterText(
      find.byKey(const Key('parent_qr_uri_field')),
      'chronos://pair?v=2&id=DEV-1&code=12345678',
    );
    await tester.enterText(
      find.byKey(const Key('parent_qr_manual_addr_field')),
      '127.0.0.1:15548',
    );

    // Troca para aba PIN: campos devem estar independentes (URI não vaza para aba PIN)
    await tester.tap(find.text(tr.viaSenhaPin));
    await tester.pumpAndSettle();
    final pinField = tester.widget<TextField>(find.byKey(const Key('parent_pin_input_field')));
    expect(pinField.controller?.text ?? '', isEmpty);

    // Volta para aba QR e envia: endereço manual deve ser repassado
    await tester.tap(find.text(tr.viaQrCode));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.byKey(const Key('parent_pair_qr_submit_btn')));
    await tester.tap(find.byKey(const Key('parent_pair_qr_submit_btn')));
    await tester.pumpAndSettle();

    expect(fakeApi.lastPairCode, 'chronos://pair?v=2&id=DEV-1&code=12345678');
    expect(fakeApi.lastPairAddr, '127.0.0.1:15548');
  });
}
