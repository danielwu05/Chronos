import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/screens/onboarding_screen.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _AndroidOnboardingFakeApi extends FakeRustLibApi {
  String? savedAppMode;
  String? savedDeviceRole;
  String? savedPairingSecret;
  final String fakeAppMode = 'PARENTAL';
  bool fakeAntiCheatActive = false;
  String fakeAntiCheatMode = 'OFF';
  bool simulatePaired = false;
  final List<String> eventLog = <String>[];

  @override
  Future<SyncStatusDto> crateApiSyncGetSyncStatus() async {
    return SyncStatusDto(
      deviceId: 'android-device-1',
      appMode: 'PARENTAL',
      deviceRole: 'CHILD',
      isPaired: simulatePaired,
      syncPort: 5548,
      serverListening: true,
      localAddresses: const ['127.0.0.1:5548'],
      lastSyncUtc: PlatformInt64Util.from(0),
      keyEpoch: BigInt.from(simulatePaired ? 1 : 0),
      pairedDevices: simulatePaired
          ? [
              PairedDeviceDto(
                deviceId: 'parent-1',
                displayName: 'PC Pai',
                role: 'PARENT',
                platform: 'linux',
                peerAddr: '192.168.1.10:5548',
                pairedAtUtc: PlatformInt64Util.from(1700000000),
                lastSeenUtc: PlatformInt64Util.from(1700000010),
                lastSeqApplied: BigInt.one,
                lastSyncStatus: 'ok',
              ),
            ]
          : const [],
      discoveredPeers: const [],
    );
  }

  @override
  Future<ActionFeedback> crateApiSyncVerifyGuardianPassword({
    required String password,
  }) async {
    final ok = password.trim() == '1234';
    return ActionFeedback(
      success: ok,
      message: ok ? 'ok' : 'Senha incorreta',
    );
  }

  @override
  Future<OnboardingStateDto> crateApiSimpleGetOnboardingState() async {
    return OnboardingStateDto(
      isOnboarded: true,
      appMode: fakeAppMode,
      deviceRole: 'CHILD',
      deviceId: 'android-device-1',
      pairingCode: 'CHR-9001',
      isPaired: false,
      pairingPayloadQr: 'chronos://pair?code=CHR-9001',
    );
  }

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async {
    return AntiCheatStateDto(
      isActive: fakeAntiCheatActive,
      mode: fakeAntiCheatMode,
      nukeRemainingSeconds: fakeAntiCheatMode == 'NUKE' ? 3600 : 0,
      challengeText: fakeAntiCheatActive ? 'Texto de desafio para teste' : '',
    );
  }

  @override
  Future<ActionFeedback> crateApiSimpleVerifyAndPairDevice({
    required String codeOrPassword,
  }) async {
    final ok = codeOrPassword.trim() == '1234' ||
        codeOrPassword.trim().toUpperCase() == 'CHR-9001';
    return ActionFeedback(
      success: ok,
      message: ok ? 'ok' : 'PIN incorreto',
    );
  }

  @override
  Future<ActionFeedback> crateApiSimpleSaveOnboardingChoice({
    required String appMode,
    required String deviceRole,
    String? pairingSecret,
  }) async {
    savedAppMode = appMode;
    savedDeviceRole = deviceRole;
    savedPairingSecret = pairingSecret;
    return const ActionFeedback(success: true, message: 'ok');
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel(AndroidPlatformServices.channelName);
  late Map<String, bool> permissionsStatus;
  late bool isDeviceOwner;
  late List<MethodCall> recordedCalls;
  final fakeApi = _AndroidOnboardingFakeApi();

  setUpAll(() {
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    permissionsStatus = <String, bool>{
      'accessibility': false,
      'usageStats': true,
      'notifications': false,
      'batteryOptimizationIgnored': false,
      'vpn': false,
      'deviceAdmin': false,
      'deviceOwner': false,
    };
    isDeviceOwner = false;
    recordedCalls = <MethodCall>[];
    fakeApi.savedAppMode = null;
    fakeApi.savedDeviceRole = null;
    fakeApi.savedPairingSecret = null;
    fakeApi.fakeAntiCheatActive = false;
    fakeApi.fakeAntiCheatMode = 'OFF';
    fakeApi.simulatePaired = false;
    fakeApi.eventLog.clear();
    setAppLanguageCode('pt-BR');

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (MethodCall call) async {
      recordedCalls.add(call);
      switch (call.method) {
        case 'getPermissionsStatus':
          return Map<String, bool>.from(permissionsStatus);
        case 'isDeviceOwnerApp':
          return isDeviceOwner;
        case 'openPermissionScreen':
          final args = Map<String, dynamic>.from(call.arguments as Map);
          final perm = args['permission'] as String?;
          if (perm == 'accessibility') permissionsStatus['accessibility'] = true;
          if (perm == 'usageStats') permissionsStatus['usageStats'] = true;
          if (perm == 'notifications') permissionsStatus['notifications'] = true;
          if (perm == 'batteryOptimization') permissionsStatus['batteryOptimizationIgnored'] = true;
          if (perm == 'vpn') permissionsStatus['vpn'] = true;
          if (perm == 'deviceAdmin') permissionsStatus['deviceAdmin'] = true;
          return true;
        case 'syncParentalDeviceOwnerPolicies':
          fakeApi.eventLog.add('syncParentalDeviceOwnerPolicies:${call.arguments}');
          return isDeviceOwner;
        case 'getOrCreateLocalApiToken':
          return 'ff_android_secret_token_9988';
        case 'copyToClipboard':
          return true;
        default:
          return null;
      }
    });
  });

  tearDown(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
  });

  Widget wrap(Widget child) {
    return MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(body: child),
    );
  }

  testWidgets('Onboarding Android percorre uma tela por permissão com estado, botão e aviso sem Acessibilidade', (tester) async {
    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var completed = false;
    await tester.pumpWidget(
      wrap(
        OnboardingScreen(
          isAndroidOverride: true,
          onOnboardingCompleted: () => completed = true,
        ),
      ),
    );
    await tester.pumpAndSettle();

    // Passo 0 -> Modo Pessoal
    await tester.ensureVisible(find.text(tr.configurarBloqueiosPessoais));
    await tester.tap(find.text(tr.configurarBloqueiosPessoais));
    await tester.pumpAndSettle();

    // Passo 3 (sem card de navegador desktop) -> Continuar para permissões
    expect(find.text(tr.protecaoObrigatoriaEmTodosOsNavegadores), findsNothing);
    await tester.ensureVisible(find.text(tr.androidContinuarParaPermissoes));
    await tester.tap(find.text(tr.androidContinuarParaPermissoes));
    await tester.pumpAndSettle();

    // Tela 1/6: Acessibilidade (Falta + aviso de que só registra uso)
    expect(find.text(tr.androidPermAcessibilidadeTitulo), findsOneWidget);
    expect(find.text(tr.androidPermStatusFalta), findsOneWidget);
    expect(find.byKey(const Key('accessibility_only_usage_warning')), findsOneWidget);
    expect(find.text(tr.androidPermSemAcessibilidadeAviso), findsOneWidget);

    // Abre tela de Acessibilidade -> canal mockado concede -> muda para Feito e some aviso
    await tester.ensureVisible(find.byKey(const Key('open_perm_accessibility_btn')));
    await tester.tap(find.byKey(const Key('open_perm_accessibility_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermStatusFeito), findsOneWidget);
    expect(find.byKey(const Key('accessibility_only_usage_warning')), findsNothing);

    // Avança para Tela 2/6: Acesso ao uso (já vem Feito no mock)
    await tester.ensureVisible(find.byKey(const Key('android_perm_next_btn')));
    await tester.tap(find.byKey(const Key('android_perm_next_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermUsoTitulo), findsOneWidget);
    expect(find.text(tr.androidPermStatusFeito), findsOneWidget);

    // Avança para Tela 3/6: Notificações (13+)
    await tester.tap(find.byKey(const Key('android_perm_next_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermNotifTitulo), findsOneWidget);
    expect(find.text(tr.androidPermStatusFalta), findsOneWidget);
    await tester.tap(find.byKey(const Key('open_perm_notifications_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermStatusFeito), findsOneWidget);

    // Avança para Tela 4/6: Ignorar otimização de bateria
    await tester.tap(find.byKey(const Key('android_perm_next_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermBateriaTitulo), findsOneWidget);
    await tester.tap(find.byKey(const Key('open_perm_batteryOptimization_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermStatusFeito), findsOneWidget);

    // Avança para Tela 5/6: VPN
    await tester.tap(find.byKey(const Key('android_perm_next_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermVpnTitulo), findsOneWidget);
    await tester.tap(find.byKey(const Key('open_perm_vpn_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermStatusFeito), findsOneWidget);

    // Avança para Tela 6/6: Device Admin e conclui
    await tester.tap(find.byKey(const Key('android_perm_next_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermDeviceAdminTitulo), findsOneWidget);
    await tester.tap(find.byKey(const Key('open_perm_deviceAdmin_btn')));
    await tester.pumpAndSettle();
    expect(find.text(tr.androidPermStatusFeito), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('android_perm_next_btn')));
    await tester.tap(find.byKey(const Key('android_perm_next_btn')));
    await tester.pumpAndSettle();

    expect(completed, isTrue);
    expect(fakeApi.savedAppMode, 'SELF_CONTROL');

    final openedPerms = recordedCalls
        .where((c) => c.method == 'openPermissionScreen')
        .map((c) => (c.arguments as Map)['permission'])
        .toList();
    expect(
      openedPerms,
      ['accessibility', 'notifications', 'batteryOptimization', 'vpn', 'deviceAdmin'],
    );
  });

  testWidgets('Onboarding Parental Android oferece Device Admin vs Device Owner, guia ADB e aplica políticas quando ativo', (tester) async {
    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var completed = false;
    await tester.pumpWidget(
      wrap(
        OnboardingScreen(
          isAndroidOverride: true,
          onOnboardingCompleted: () => completed = true,
        ),
      ),
    );
    await tester.pumpAndSettle();

    // Passo 0 -> Parental -> Filho -> Pareamento -> Proteção Parental Android
    await tester.ensureVisible(find.text(tr.configurarControleParental));
    await tester.tap(find.text(tr.configurarControleParental));
    await tester.pumpAndSettle();

    await tester.ensureVisible(find.text(tr.configurarComoDispositivoFilho));
    await tester.tap(find.text(tr.configurarComoDispositivoFilho));
    await tester.pumpAndSettle();

    // Sem pareamento real, o botão de continuar fica desabilitado (P-3)
    final btnBefore = tester.widget<FilledButton>(
      find.byKey(const Key('parental_pairing_finish_btn')),
    );
    expect(btnBefore.onPressed, isNull);

    // Simula pareamento recebido pelo pai e aguarda o próximo ciclo de polling
    fakeApi.simulatePaired = true;
    await tester.pump(const Duration(milliseconds: 1400));
    await tester.pumpAndSettle();

    await tester.ensureVisible(find.text(tr.androidContinuar));
    await tester.tap(find.text(tr.androidContinuar));
    await tester.pumpAndSettle();

    expect(find.text(tr.androidDeviceAdminOpcaoTitulo), findsOneWidget);
    expect(find.text(tr.androidDeviceOwnerOpcaoTitulo), findsOneWidget);
    expect(find.text(tr.androidDeviceOwnerInativoBadge), findsOneWidget);

    // Seleciona Device Owner -> exibe guia passo a passo e comando ADB
    await tester.ensureVisible(find.byKey(const Key('parental_option_device_owner')));
    await tester.tap(find.byKey(const Key('parental_option_device_owner')));
    await tester.pumpAndSettle();

    expect(find.text(tr.androidDeviceOwnerGuiaTitulo), findsOneWidget);
    expect(
      find.text('adb shell dpm set-device-owner io.github.danielwu05.chronos/.ChronosDeviceAdminReceiver'),
      findsOneWidget,
    );

    // Simula ativação via ADB e verifica detecção de isDeviceOwnerApp
    isDeviceOwner = true;
    await tester.ensureVisible(find.byKey(const Key('verify_device_owner_btn')));
    await tester.tap(find.byKey(const Key('verify_device_owner_btn')));
    await tester.pumpAndSettle();

    expect(find.text(tr.androidDeviceOwnerAtivoBadge), findsOneWidget);
    expect(find.text(tr.androidDeviceOwnerGuiaTitulo), findsNothing);

    // Avança pelas 6 telas de permissão até concluir
    await tester.ensureVisible(find.byKey(const Key('parental_protection_continue_btn')));
    await tester.tap(find.byKey(const Key('parental_protection_continue_btn')));
    await tester.pumpAndSettle();

    for (var i = 0; i < 6; i++) {
      await tester.ensureVisible(find.byKey(const Key('android_perm_next_btn')));
      await tester.tap(find.byKey(const Key('android_perm_next_btn')));
      await tester.pumpAndSettle();
    }

    expect(completed, isTrue);
    expect(fakeApi.savedAppMode, 'PARENTAL');
    expect(fakeApi.savedDeviceRole, 'CHILD');
    final syncCalls = recordedCalls
        .where((c) => c.method == 'syncParentalDeviceOwnerPolicies')
        .toList();
    expect(syncCalls, isNotEmpty);
    expect(syncCalls.last.arguments, {'active': true});
  });

  testWidgets('Configurações Android exibe seção de pareamento do Firefox com mostrar/copiar token e exige PIN antes de remover políticas', (tester) async {
    tester.view.physicalSize = const Size(600, 1800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var resetCalled = false;
    isDeviceOwner = true;

    await tester.runAsync(() async {
      await tester.pumpWidget(
        wrap(
          GeneralSettingsView(
            isAndroidOverride: true,
            onResetOnboarding: () {
              fakeApi.eventLog.add('onResetOnboarding');
              resetCalled = true;
            },
            onSettingsChanged: () {},
          ),
        ),
      );
      for (var i = 0; i < 20; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 50));
        await tester.pump();
        if (find.text(tr.androidFirefoxPairingTitulo).evaluate().isNotEmpty) break;
      }
    });
    await tester.pumpAndSettle();

    expect(find.text(tr.androidFirefoxPairingTitulo), findsOneWidget);
    expect(find.text(tr.androidFirefoxPairingInstrucoes), findsOneWidget);
    // Token oculto inicialmente
    expect(find.text('ff_android_secret_token_9988'), findsNothing);

    // Mostrar token
    await tester.ensureVisible(find.byKey(const Key('android_toggle_token_visibility_btn')));
    await tester.tap(find.byKey(const Key('android_toggle_token_visibility_btn')));
    await tester.pumpAndSettle();
    expect(find.text('ff_android_secret_token_9988'), findsOneWidget);

    // Copiar token
    await tester.ensureVisible(find.byKey(const Key('android_copy_token_btn')));
    await tester.tap(find.byKey(const Key('android_copy_token_btn')));
    await tester.pumpAndSettle();
    final copyCall = recordedCalls.lastWhere((c) => c.method == 'copyToClipboard');
    expect(copyCall.arguments, {'text': 'ff_android_secret_token_9988'});

    // 1. Apertar o botão NÃO remove políticas antes da verificação do PIN
    await tester.ensureVisible(find.text(tr.trocarModoRefazerCadastro));
    await tester.tap(find.text(tr.trocarModoRefazerCadastro));
    await tester.pumpAndSettle();

    expect(find.byKey(const Key('guardian_pin_dialog')), findsOneWidget);
    expect(resetCalled, isFalse);
    expect(
      recordedCalls.where((c) => c.method == 'syncParentalDeviceOwnerPolicies'),
      isEmpty,
    );

    // 2. Errar o PIN -> mantém diálogo, erro exibido, não reseta e políticas continuam aplicadas
    await tester.enterText(find.byKey(const Key('guardian_pin_field')), '0000');
    await tester.tap(find.byKey(const Key('guardian_pin_confirm_btn')));
    await tester.pumpAndSettle();

    expect(find.text(tr.parentalPinIncorreto), findsOneWidget);
    expect(find.byKey(const Key('guardian_pin_dialog')), findsOneWidget);
    expect(resetCalled, isFalse);
    expect(
      recordedCalls.where((c) => c.method == 'syncParentalDeviceOwnerPolicies'),
      isEmpty,
    );

    // 3. Cancelar o diálogo -> políticas continuam aplicadas e reset não acontece
    await tester.tap(find.byKey(const Key('guardian_pin_cancel_btn')));
    await tester.pumpAndSettle();

    expect(find.byKey(const Key('guardian_pin_dialog')), findsNothing);
    expect(resetCalled, isFalse);
    expect(
      recordedCalls.where((c) => c.method == 'syncParentalDeviceOwnerPolicies'),
      isEmpty,
    );

    // 4. Informar PIN válido -> reseta primeiro e só depois limpa políticas Device Owner
    await tester.ensureVisible(find.text(tr.trocarModoRefazerCadastro));
    await tester.tap(find.text(tr.trocarModoRefazerCadastro));
    await tester.pumpAndSettle();

    await tester.enterText(find.byKey(const Key('guardian_pin_field')), '1234');
    await tester.tap(find.byKey(const Key('guardian_pin_confirm_btn')));
    await tester.pumpAndSettle();

    expect(resetCalled, isTrue);
    final clearCall = recordedCalls.lastWhere((c) => c.method == 'syncParentalDeviceOwnerPolicies');
    expect(clearCall.arguments, {'active': false, 'guardianAuthorized': true});
    expect(
      fakeApi.eventLog,
      [
        'onResetOnboarding',
        'syncParentalDeviceOwnerPolicies:{active: false, guardianAuthorized: true}',
      ],
    );
  });

  testWidgets('Trocar modo com Anti-Burla ativo bloqueia reset e mantém políticas Device Owner', (tester) async {
    tester.view.physicalSize = const Size(600, 1800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var resetCalled = false;
    isDeviceOwner = true;
    fakeApi.fakeAntiCheatActive = true;
    fakeApi.fakeAntiCheatMode = 'NUKE';

    await tester.runAsync(() async {
      await tester.pumpWidget(
        wrap(
          GeneralSettingsView(
            isAndroidOverride: true,
            onResetOnboarding: () => resetCalled = true,
            onSettingsChanged: () {},
          ),
        ),
      );
      for (var i = 0; i < 20; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 50));
        await tester.pump();
        if (find.text(tr.trocarModoRefazerCadastro).evaluate().isNotEmpty) break;
      }
    });
    await tester.pumpAndSettle();

    // NUKE ativo bloqueia imediatamente
    await tester.ensureVisible(find.text(tr.trocarModoRefazerCadastro));
    await tester.tap(find.text(tr.trocarModoRefazerCadastro));
    await tester.pumpAndSettle();

    expect(find.text(tr.resetBloqueadoNukeAtivo), findsOneWidget);
    expect(find.byKey(const Key('guardian_pin_dialog')), findsNothing);
    expect(resetCalled, isFalse);
    expect(
      recordedCalls.where((c) => c.method == 'syncParentalDeviceOwnerPolicies'),
      isEmpty,
    );

    // CHALLENGE ativo exige concluir o desafio; se fechar sem resolver, não pede PIN nem remove políticas
    fakeApi.fakeAntiCheatMode = 'CHALLENGE';
    await tester.ensureVisible(find.text(tr.trocarModoRefazerCadastro));
    await tester.tap(find.text(tr.trocarModoRefazerCadastro));
    await tester.pumpAndSettle();

    expect(find.text(tr.protecaoAntiCheatAtiva), findsOneWidget);
    await tester.tap(find.byType(IconButton).last);
    await tester.pumpAndSettle();

    expect(find.byKey(const Key('guardian_pin_dialog')), findsNothing);
    expect(resetCalled, isFalse);
    expect(
      recordedCalls.where((c) => c.method == 'syncParentalDeviceOwnerPolicies'),
      isEmpty,
    );
  });
}
