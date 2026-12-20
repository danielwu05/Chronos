import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_icons.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:chronos_app/widgets/chronos_wheel_picker.dart';
import 'package:chronos_app/widgets/my_devices_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

class _Adv3FakeRustApi extends FakeRustLibApi {
  @override
  Future<List<InstalledAppDto>> crateApiSimpleGetInstalledApplications() async =>
      const [
        InstalledAppDto(
          id: 'firefox',
          name: 'Firefox',
          exec: 'firefox',
          iconName: '',
          iconPath: '',
        ),
      ];
}

Widget _wrapPt(Widget child) => MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      home: Scaffold(body: child),
    );

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final fakeApi = _Adv3FakeRustApi();

  setUpAll(() {
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    appLocale.value = const Locale('pt');
    fakeApi.rules = [];
    fakeApi.whitelistGroups = [];
    ChronosProfile.isDevOverride = null;
  });

  // ───────────────────────── BP-8-SCHEME ─────────────────────────
  test('adv3_bp8_scheme: pagina /blocked preserva http:// original ao redirecionar Android', () async {
    // 1. O HTML gerado preserva http:// quando recebe originalUrl http://...
    final html = WebBlockServer.generateBlockedHtmlForTest(
      displayName: 'info.cern.ch',
      entityId: 'rule_http',
      site: 'info.cern.ch',
      originalUrl: 'http://info.cern.ch/',
      dailyQuotaText: '5m',
      emergencyTokens: 2,
      readOnly: true,
      isAndroid: true,
    );
    expect(html, contains('"http://info.cern.ch/"'));

    // 2. Ao interceptar http://info.cern.ch/ no Android, a URL enviada para /blocked
    // precisa preservar http://info.cern.ch/ (não forçar https://).
    PlatformServices.setTestOverride(AndroidPlatformServices());
    const methodChannel = MethodChannel(AndroidPlatformServices.channelName);
    final methodCalls = <MethodCall>[];

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, (call) async {
      methodCalls.add(call);
      if (call.method == 'navigateBrowserTo') return true;
      if (call.method == 'getPermissionsStatus') {
        return <String, bool>{
          'usageStats': true,
          'notifications': true,
          'overlay': false,
          'batteryOptimizationIgnored': true,
          'accessibility': true,
          'vpn': false,
          'deviceAdmin': false,
          'deviceOwner': false,
        };
      }
      return true;
    });

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      evaluateForegroundFn: (target) async => ForegroundDecisionDto(
        identity: target,
        isBlocked: target.contains('info.cern.ch'),
        reason: 'quota_exceeded',
        matchedEntityId: 'rule_http',
        displayName: 'CERN HTTP',
        remainingSeconds: PlatformInt64Util.from(0),
        dailyQuotaSeconds: PlatformInt64Util.from(300),
        consumedSeconds: PlatformInt64Util.from(300),
        isWhitelisted: false,
        secondsUntilUnlock: null,
        customReason: '',
        breathSeconds: PlatformInt64Util.from(0),
        requiresBreath: false,
        breathGraceUntilUtc: null,
      ),
      recordOpenAttemptFn: ({required entity, required ruleId, required kind}) async => true,
      getTodayAttemptsCountFn: (_) async => 1,
    );

    await service.start();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('http://info.cern.ch/');

    final nav = methodCalls.lastWhere((c) => c.method == 'navigateBrowserTo');
    final navUrl = Uri.parse((nav.arguments as Map)['url'] as String);
    expect(
      navUrl.queryParameters['url'],
      startsWith('http://info.cern.ch'),
      reason: 'BP-8-SCHEME: site HTTP original nao pode virar https:// na pagina /blocked',
    );

    await service.stop();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, null);
  });

  // ───────────────────────── AB-DIALOG-A11Y ─────────────────────────
  testWidgets('adv3_ab_dialog_a11y_close: botao fechar do dialogo AB tem rotulo para leitor de tela',
      (tester) async {
    final semantics = tester.ensureSemantics();

    await tester.pumpWidget(
      _wrapPt(
        AntiCheatDialog(
          onStateChanged: () {},
          isAndroidOverride: true,
          getAntiCheatStateOverride: () async => const AntiCheatStateDto(
            isActive: true,
            mode: 'CHALLENGE',
            nukeRemainingSeconds: 0,
            challengeText: 'Digite exatamente este texto de teste',
          ),
          getOnboardingStateOverride: () async => const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'SELF_CONTROL',
            deviceRole: 'NONE',
            deviceId: 'D1',
            pairingCode: 'P1',
            isPaired: false,
            pairingPayloadQr: '',
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    final closeBtnFinder = find.ancestor(
      of: find.byWidgetPredicate(
        (w) => w is ChronosIcon && w.glyph == ChronosGlyph.close,
      ),
      matching: find.byType(IconButton),
    );
    expect(closeBtnFinder, findsOneWidget);
    final closeSem = tester.getSemantics(closeBtnFinder);
    expect(
      closeSem.label.trim(),
      isNotEmpty,
      reason: 'AB-DIALOG-A11Y: botao fechar (X) do dialogo AB nao tem tooltip/Semantics label',
    );
    semantics.dispose();
  });

  testWidgets('adv3_ab_dialog_a11y_field: campo do desafio AB possui rotulo semantico',
      (tester) async {
    final semantics = tester.ensureSemantics();

    await tester.pumpWidget(
      _wrapPt(
        AntiCheatDialog(
          onStateChanged: () {},
          isAndroidOverride: true,
          getAntiCheatStateOverride: () async => const AntiCheatStateDto(
            isActive: true,
            mode: 'CHALLENGE',
            nukeRemainingSeconds: 0,
            challengeText: 'Digite exatamente este texto de teste',
          ),
          getOnboardingStateOverride: () async => const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'SELF_CONTROL',
            deviceRole: 'NONE',
            deviceId: 'D1',
            pairingCode: 'P1',
            isPaired: false,
            pairingPayloadQr: '',
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    final fieldFinder = find.byType(TextField);
    expect(fieldFinder, findsOneWidget);
    final tf = tester.widget<TextField>(fieldFinder);
    final fieldSem = tester.getSemantics(fieldFinder);
    final hasExplicitLabel = (tf.decoration?.labelText ?? '').trim().isNotEmpty ||
        fieldSem.label.trim().isNotEmpty;
    expect(
      hasExplicitLabel,
      isTrue,
      reason: 'AB-DIALOG-A11Y: campo de digitacao do desafio AB nao possui rotulo/Semantics label',
    );
    semantics.dispose();
  });

  // ───────────────────────── EC-M5 (Widget) ─────────────────────────
  testWidgets('adv3_ecm5_widget: renomear aparelho aceita emoji, limita 60/200 chars e mostra recusa visivel para espacos',
      (tester) async {
    tester.view.physicalSize = const Size(1200, 1600);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final labelCalls = <List<String?>>[];
    await tester.pumpWidget(
      _wrapPt(
        MyDevicesView(
          loadDevicesOverride: () async => [
            MyDeviceDto(
              appVersion: '',
              needsUpdate: false,
              deviceId: 'DEV-A',
              name: 'Meu PC',
              kind: 'desktop',
              platform: 'linux',
              isThis: true,
              lastSeenUtc: PlatformInt64Util.from(1700000000),
              online: true,
              todaySeconds: PlatformInt64Util.from(120),
            ),
          ],
          loadStatusOverride: () async => const SyncGroupStatusDto(
            cloudConnected: true,
            joined: true,
            cloudHasGroup: true,
            isParental: false,
          ),
          loadProviderOverride: () async => 'WebDAV',
          labelOverride: (id, name, kind) async {
            labelCalls.add([id, name, kind]);
            return const ActionFeedback(success: true, message: 'ok');
          },
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const Key('rename_device_DEV-A')));
    await tester.pumpAndSettle();

    // 1. Nome com 200 caracteres -> truncado no teto de 60.
    await tester.enterText(find.byKey(const Key('device_edit_name')), 'A' * 200);
    await tester.pump();
    final tf = tester.widget<TextField>(find.byKey(const Key('device_edit_name')));
    expect(tf.controller!.text.length, 60);

    // 2. Nome com emoji -> salva preservando emoji.
    await tester.enterText(find.byKey(const Key('device_edit_name')), '📱 Celular 🚀');
    await tester.tap(find.byKey(const Key('device_edit_save')));
    await tester.pumpAndSettle();
    expect(labelCalls.last, ['DEV-A', '📱 Celular 🚀', null]);

    // 3. Só espaços -> não pode salvar E precisa dar recusa visível (erro ou botão desabilitado).
    await tester.tap(find.byKey(const Key('rename_device_DEV-A')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('device_edit_name')), '     ');
    await tester.pump();
    final saveBtn = tester.widget<FilledButton>(find.byKey(const Key('device_edit_save')));
    await tester.tap(find.byKey(const Key('device_edit_save')));
    await tester.pumpAndSettle();
    expect(labelCalls, hasLength(1), reason: 'so espacos nao pode chamar labelOverride');

    final errorTexts = find.descendant(
      of: find.byKey(const Key('device_edit_dialog')),
      matching: find.byWidgetPredicate(
        (w) => w is Text && (w.data ?? '').toLowerCase().contains('vazio'),
      ),
    );
    expect(
      saveBtn.onPressed == null || errorTexts.evaluate().isNotEmpty,
      isTrue,
      reason: 'EC-M5: salvar com so espacos nao mostrou aviso visivel nem desabilitou o botao (recusa muda)',
    );
  });

  // ───────────────────────── EC-E1 (Widget) ─────────────────────────
  testWidgets('adv3_ece1_widget: AddBlockDialog suporta 23:59, RTL+emoji e recusa nome vazio/duplicado',
      (tester) async {
    final prevOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      if (details.exceptionAsString().contains('ListTile background color')) return;
      prevOnError?.call(details);
    };
    addTearDown(() => FlutterError.onError = prevOnError);

    fakeApi.rules = [
      RuleItemDto(
        entityId: 'r_exist',
        displayName: 'Redes',
        dailyQuotaSeconds: PlatformInt64Util.from(1800),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'SITE',
        pattern: 'reddit.com',
        breathSeconds: 0,
      ),
    ];

    tester.view.physicalSize = const Size(1366, 950);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    BlockConfigResult? saved;
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: Scaffold(
          body: Builder(
            builder: (ctx) => ElevatedButton(
              onPressed: () async {
                saved = await AddBlockDialog.show(ctx);
              },
              child: const Text('Open'),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();

    // 1. RTL + emoji no campo de nome não pode quebrar/dar overflow.
    final nameField = find.byWidgetPredicate(
      (w) => w is TextField && w.decoration?.labelText == tr.nomeDaSessaoDeFoco,
    );
    expect(nameField, findsOneWidget);
    await tester.enterText(nameField, 'قاعدة 📱 اختبار');
    await tester.pump();
    expect(tester.takeException(), isNull);

    // Seleciona um app e avança para o passo 1 (seletor de cota).
    await tester.tap(find.text('Firefox'));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.avancarTempoDeTelaRegras));
    await tester.pumpAndSettle();

    // 2. Teto 23:59 (decisão RULE-LIMITS): o tambor de horas precisa alcançar 23 h (itemCount >= 24).
    final hourWheel = tester.widget<ChronosWheelPicker>(
      find.byWidgetPredicate(
        (w) => w is ChronosWheelPicker && w.label(0).endsWith(' h'),
      ),
    );
    expect(
      hourWheel.itemCount,
      greaterThanOrEqualTo(24),
      reason: 'EC-E1 / RULE-LIMITS: tambor de horas para em ${hourWheel.itemCount - 1}h em vez de 23h59',
    );
    expect(saved, isNull);
  });

  testWidgets('adv3_ece1_widget_name_validation: nome vazio gera automatico unico e digitado duplicado mostra erro',
      (tester) async {
    final prevOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      if (details.exceptionAsString().contains('ListTile background color')) return;
      prevOnError?.call(details);
    };
    addTearDown(() => FlutterError.onError = prevOnError);

    fakeApi.rules = [
      RuleItemDto(
        entityId: 'r_exist',
        displayName: 'Redes',
        dailyQuotaSeconds: PlatformInt64Util.from(1800),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'SITE',
        pattern: 'reddit.com',
        breathSeconds: 0,
      ),
    ];

    tester.view.physicalSize = const Size(1366, 950);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    BlockConfigResult? lastSaved;
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: Scaffold(
          body: Builder(
            builder: (ctx) => ElevatedButton(
              onPressed: () async {
                lastSaved = await AddBlockDialog.show(ctx);
              },
              child: const Text('Open'),
            ),
          ),
        ),
      ),
    );

    // 1. Nome digitado duplicado (com espaços e caixa diferente) -> mensagem visível de duplicado.
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Firefox'));
    await tester.pumpAndSettle();
    final nameField = find.byWidgetPredicate(
      (w) => w is TextField && w.decoration?.labelText == tr.nomeDaSessaoDeFoco,
    );
    await tester.enterText(nameField, '  redes  ');
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.avancarTempoDeTelaRegras));
    await tester.pumpAndSettle();
    expect(find.text(tr.erroNomeRegraDuplicado), findsOneWidget);

    // 2. Nome só com espaços -> tratado como em branco -> nome automático do app ('Firefox').
    await tester.enterText(nameField, '   ');
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.avancarTempoDeTelaRegras));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.salvarGrupoDeFoco));
    await tester.pumpAndSettle();
    expect(lastSaved?.displayName, 'Firefox');

    // 3. App escolhido sem nome cujo nome já existe -> 'Firefox 2'.
    fakeApi.rules = [
      ...fakeApi.rules!,
      RuleItemDto(
        entityId: 'r_ff',
        displayName: 'Firefox',
        dailyQuotaSeconds: PlatformInt64Util.from(1800),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'GROUP',
        pattern: '{}',
        breathSeconds: 0,
      ),
    ];
    lastSaved = null;
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Firefox'));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.avancarTempoDeTelaRegras));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.salvarGrupoDeFoco));
    await tester.pumpAndSettle();
    expect(lastSaved?.displayName, 'Firefox 2');

    // 4. Duas sessões seguidas sem app e sem nome -> 'Sessão de Foco' e 'Sessão de Foco 2'.
    lastSaved = null;
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.sitesEPalavrasP0(0)));
    await tester.pumpAndSettle();
    final siteField = find.byWidgetPredicate(
      (w) => w is TextField && w.decoration?.hintText == tr.digiteDominioOuPalavraChaveEx,
    );
    await tester.enterText(siteField, 'example.com');
    await tester.tap(find.text(tr.adicionar));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.avancarTempoDeTelaRegras));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.salvarGrupoDeFoco));
    await tester.pumpAndSettle();
    expect(lastSaved?.displayName, tr.sessaoDeFoco);

    fakeApi.rules = [
      ...fakeApi.rules!,
      RuleItemDto(
        entityId: 'r_focus1',
        displayName: tr.sessaoDeFoco,
        dailyQuotaSeconds: PlatformInt64Util.from(1800),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(0),
        targetType: 'GROUP',
        pattern: '{}',
        breathSeconds: 0,
      ),
    ];
    lastSaved = null;
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.sitesEPalavrasP0(0)));
    await tester.pumpAndSettle();
    await tester.enterText(siteField, 'example.org');
    await tester.tap(find.text(tr.adicionar));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.avancarTempoDeTelaRegras));
    await tester.pumpAndSettle();
    await tester.tap(find.text(tr.salvarGrupoDeFoco));
    await tester.pumpAndSettle();
    expect(lastSaved?.displayName, '${tr.sessaoDeFoco} 2');
  });

  test('adv3_bp8_scheme_extra: https:// preservado e URL sem esquema nao ganha http://', () {
    expect(
      AndroidEnforcementService.resolveOriginalBlockedUrl('https://example.com/a', 'example.com'),
      'https://example.com/a',
    );
    expect(
      AndroidEnforcementService.resolveOriginalBlockedUrl('info.cern.ch', 'info.cern.ch'),
      'https://info.cern.ch',
    );
    expect(
      AndroidEnforcementService.resolveOriginalBlockedUrl(null, 'info.cern.ch'),
      'https://info.cern.ch',
    );
  });

  testWidgets('adv3_ecm5_extra: exatamente 60 e 61 grafemas com emoji', (tester) async {
    tester.view.physicalSize = const Size(1200, 1600);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    await tester.pumpWidget(
      _wrapPt(
        MyDevicesView(
          loadDevicesOverride: () async => [
            MyDeviceDto(
              appVersion: '',
              needsUpdate: false,
              deviceId: 'DEV-A',
              name: 'Meu PC',
              kind: 'desktop',
              platform: 'linux',
              isThis: true,
              lastSeenUtc: PlatformInt64Util.from(1700000000),
              online: true,
              todaySeconds: PlatformInt64Util.from(120),
            ),
          ],
          loadStatusOverride: () async => const SyncGroupStatusDto(
            cloudConnected: true,
            joined: true,
            cloudHasGroup: true,
            isParental: false,
          ),
          loadProviderOverride: () async => 'WebDAV',
          labelOverride: (_, _, _) async => const ActionFeedback(success: true, message: 'ok'),
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const Key('rename_device_DEV-A')));
    await tester.pumpAndSettle();

    final exactly60 = '🚀' * 60;
    await tester.enterText(find.byKey(const Key('device_edit_name')), exactly60);
    await tester.pump();
    var tf = tester.widget<TextField>(find.byKey(const Key('device_edit_name')));
    expect(tf.controller!.text.characters.length, 60);

    final sixtyOne = '🚀' * 61;
    await tester.enterText(find.byKey(const Key('device_edit_name')), sixtyOne);
    await tester.pump();
    tf = tester.widget<TextField>(find.byKey(const Key('device_edit_name')));
    expect(tf.controller!.text.characters.length, 60);
  });
}
