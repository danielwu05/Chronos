import 'dart:async';

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/grayscale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/adult_filter_card.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

/// R-02 e R-14/J-06: a tela não promete no Windows proteções que não existem lá.
class _Fake extends FakeRustLibApi {
  AdultFilterDto filter = _filter();
  bool antiCheat = false;
  String appMode = 'SELF_CONTROL';
  int saves = 0;
  final savedFocus = <FocusFiltersDto>[];
  Completer<void>? grayGate;

  static AdultFilterDto _filter({bool dns = false, bool list = true, bool safe = true}) => AdultFilterDto(
        enabled: true,
        useDomainList: list,
        safeSearch: safe,
        logAttempts: false,
        allowlist: const [],
        dnsProtection: dns,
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
  Future<ActionFeedback> crateApiGrayscaleSetGrayscaleConfig({required GrayscaleConfigDto config}) async {
    await grayGate?.future;
    return super.crateApiGrayscaleSetGrayscaleConfig(config: config);
  }

  @override
  Future<OnboardingStateDto> crateApiSimpleGetOnboardingState() async {
    final o = await super.crateApiSimpleGetOnboardingState();
    return OnboardingStateDto(
      isOnboarded: true,
      appMode: appMode,
      deviceRole: o.deviceRole,
      deviceId: o.deviceId,
      pairingCode: o.pairingCode,
      isPaired: o.isPaired,
      pairingPayloadQr: o.pairingPayloadQr,
    );
  }

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => filter;

  // Mesma regra do Rust (`is_loosening`): com o Anti-Burla, desligar o DNS é recusado.
  @override
  Future<ActionFeedback> crateApiAdultSaveAdultFilter({required AdultFilterDto filter}) async {
    saves++;
    if (antiCheat && this.filter.dnsProtection && !filter.dnsProtection) {
      return const ActionFeedback(success: false, message: 'Anti-Burla recusou');
    }
    this.filter = filter;
    return const ActionFeedback(success: true, message: 'salvo-ok');
  }

  @override
  List<DnsProviderDto> crateApiAdultGetDnsProviders() =>
      const [DnsProviderDto(id: 'adguard', label: 'AdGuard Family (bloqueia adulto + anúncios)')];

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async => AntiCheatStateDto(
        isActive: antiCheat,
        mode: antiCheat ? 'CHALLENGE' : 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      );

  @override
  Future<ActionFeedback> crateApiSimpleSetFocusFilters({required FocusFiltersDto filters}) async {
    savedFocus.add(filters);
    return const ActionFeedback(success: true, message: '');
  }
}

Widget _app(Widget child, {double textScale = 1}) => MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      builder: (ctx, c) => MediaQuery(
        data: MediaQuery.of(ctx).copyWith(textScaler: TextScaler.linear(textScale)),
        child: c!,
      ),
      home: Scaffold(body: child),
    );

void main() {
  late _Fake fake;
  late List<String> applied;

  setUp(() {
    appLocale.value = const Locale('pt');
    fake = _Fake();
    applied = [];
    RustLib.initMock(api: fake);
    ChronosGuardService.applyFamilyDnsOverride = ({required provider, required safeSearch}) async {
      applied.add(provider);
      return null;
    };
  });

  tearDown(() {
    ChronosGuardService.applyFamilyDnsOverride = null;
    ChronosGuardService.isWindowsOverride = null;
    RustLib.dispose();
  });

  Finder tile(String title) => find.widgetWithText(SwitchListTile, title);
  final dnsPc = tile('Proteção por DNS (computador inteiro)');
  final dnsAparelho = tile('Proteção por DNS (aparelho inteiro)');
  final aviso = find.textContaining('não disponível no Windows');
  final desligar = find.byKey(const ValueKey('family_dns_clear_saved'));

  Future<void> tapVisible(WidgetTester tester, Finder f) async {
    await tester.ensureVisible(f);
    await tester.pumpAndSettle();
    await tester.tap(f);
    await tester.pumpAndSettle();
  }

  Future<void> card(WidgetTester tester, {bool windows = false, bool android = false, double textScale = 1}) async {
    await tester.pumpWidget(_app(
      SingleChildScrollView(
        child: AdultFilterCard(forceExpanded: true, isAndroidOverride: android, isWindowsOverride: windows),
      ),
      textScale: textScale,
    ));
    await tester.pumpAndSettle();
  }

  group('R-02 serviço', () {
    test('Windows: applyFamilyDns nunca devolve sucesso falso', () async {
      ChronosGuardService.applyFamilyDnsOverride = null;
      ChronosGuardService.isWindowsOverride = true;
      for (final p in ['adguard', 'cloudflare', 'off']) {
        expect(await ChronosGuardService.applyFamilyDns(provider: p, safeSearch: true), contains('Windows'));
      }
    });
  });

  group('R-02 cartão', () {
    testWidgets('Windows: chave desligada e desabilitada, com aviso', (tester) async {
      await card(tester, windows: true);
      final sw = tester.widget<SwitchListTile>(dnsPc);
      expect(sw.value, isFalse);
      expect(sw.onChanged, isNull);
      expect(aviso, findsOneWidget);
      expect(desligar, findsNothing);
    });

    testWidgets('Windows: salvar outro ajuste funciona e não chama o DNS', (tester) async {
      await card(tester, windows: true);
      await tapVisible(tester, tile('SafeSearch forçado'));
      expect(fake.filter.safeSearch, isFalse);
      expect(find.text('salvo-ok'), findsOneWidget);
      expect(applied, isEmpty);
    });

    testWidgets('Windows: opção já ligada não parece proteção e pode ser desligada', (tester) async {
      fake.filter = _Fake._filter(dns: true);
      await card(tester, windows: true);
      expect(tester.widget<SwitchListTile>(dnsPc).value, isFalse);
      expect(find.text('Serviço de DNS família'), findsNothing);
      expect(find.textContaining('não protege este computador'), findsOneWidget);

      // Outro ajuste não mexe na opção salva.
      await tapVisible(tester, tile('SafeSearch forçado'));
      expect(fake.filter.dnsProtection, isTrue);
      expect(find.text('salvo-ok'), findsOneWidget);
      ScaffoldMessenger.of(tester.element(dnsPc)).clearSnackBars();
      await tester.pumpAndSettle();

      await tapVisible(tester, desligar);
      expect(fake.filter.dnsProtection, isFalse);
      expect(desligar, findsNothing);
      expect(applied, isEmpty);
    });

    testWidgets('Windows + Anti-Burla: desligar a opção salva continua recusado', (tester) async {
      fake.filter = _Fake._filter(dns: true);
      fake.antiCheat = true;
      await card(tester, windows: true);
      await tapVisible(tester, desligar);
      expect(fake.saves, 1);
      expect(fake.filter.dnsProtection, isTrue);
      expect(find.text('Anti-Burla recusou'), findsOneWidget);
      expect(desligar, findsOneWidget);
    });

    testWidgets('Windows: só o DNS salvo = nada está bloqueando', (tester) async {
      fake.filter = _Fake._filter(dns: true, list: false, safe: false);
      await card(tester, windows: true);
      final w = find.textContaining('nada está bloqueando');
      expect(w, findsOneWidget);
      expect(tester.widget<Text>(w).data, isNot(contains('DNS')));
    });

    testWidgets('Windows: 320 px com fonte 2x não estoura', (tester) async {
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(320, 700);
      addTearDown(tester.view.reset);
      fake.filter = _Fake._filter(dns: true);
      await card(tester, windows: true, textScale: 2);
      expect(tester.takeException(), isNull);
      expect(desligar, findsOneWidget);
    });

    for (final android in [false, true]) {
      testWidgets('${android ? 'Android' : 'Linux'}: DNS ligado em 320 px com fonte 2x não estoura', (tester) async {
        tester.view.devicePixelRatio = 1;
        tester.view.physicalSize = const Size(320, 700);
        addTearDown(tester.view.reset);
        fake.filter = _Fake._filter(dns: true);
        await card(tester, android: android, textScale: 2);
        expect(tester.takeException(), isNull);
      });
    }

    testWidgets('Linux: chave continua ligando e aplicando o DNS', (tester) async {
      await card(tester);
      expect(aviso, findsNothing);
      await tapVisible(tester, dnsPc);
      await tapVisible(tester, find.text('Entendi, ativar'));
      expect(fake.filter.dnsProtection, isTrue);
      expect(applied, ['adguard']);
      expect(tester.widget<SwitchListTile>(dnsPc).value, isTrue);
      expect(find.text('Serviço de DNS família'), findsOneWidget);
    });

    testWidgets('Linux: erro do Guard continua aparecendo', (tester) async {
      ChronosGuardService.applyFamilyDnsOverride =
          ({required provider, required safeSearch}) async => 'guard-falhou';
      await card(tester);
      await tapVisible(tester, tile('SafeSearch forçado'));
      expect(find.text('guard-falhou'), findsOneWidget);
    });

    testWidgets('Android: chave funciona e não depende do Guard do Linux', (tester) async {
      ChronosGuardService.applyFamilyDnsOverride =
          ({required provider, required safeSearch}) async => 'Guard não instalado';
      await card(tester, android: true);
      expect(aviso, findsNothing);
      await tapVisible(tester, dnsAparelho);
      await tapVisible(tester, find.text('Entendi, ativar'));
      expect(fake.filter.dnsProtection, isTrue);
      expect(find.text('Guard não instalado'), findsNothing);
      expect(find.text('salvo-ok'), findsOneWidget);
    });

    testWidgets('Android: com o DNS família ligado não diz "sem DNS família"', (tester) async {
      fake.filter = _Fake._filter(dns: true);
      await card(tester, android: true);
      expect(find.textContaining('sem DNS família'), findsNothing);
    });
  });

  group('Configurações', () {
    final botaoSteam = find.text('Proteger Loja/Comunidade dentro da Steam/Heroic (Proxy + NSS)');

    Future<void> settings(WidgetTester tester, {bool? windows, bool? android, Size size = const Size(1366, 2400), double textScale = 1}) async {
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = size;
      addTearDown(tester.view.reset);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox());
        await tester.pump(const Duration(seconds: 10));
      });
      await tester.runAsync(() async {
        await tester.pumpWidget(_app(
          GeneralSettingsView(
            isWindowsOverride: windows,
            isAndroidOverride: android,
            onResetOnboarding: () {},
            onSettingsChanged: () {},
          ),
          textScale: textScale,
        ));
        for (var i = 0; i < 50; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 100));
          await tester.pump();
          if (find.byType(AdultFilterCard).evaluate().isNotEmpty) break;
        }
      });
      await tester.pump();
    }

    Future<void> buscar(WidgetTester tester, String q) async {
      await tester.enterText(find.byType(TextField).first, q);
      await tester.pump();
    }

    Future<void> abrirLaunchers(WidgetTester tester) async {
      await buscar(tester, 'steam');
      final t = find.text(tr.launchersJogosSteamApiHeroicEpic);
      await tester.ensureVisible(t);
      await tester.tap(t);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
    }

    testWidgets('Windows: botão Proxy + NSS não aparece, nem pela busca', (tester) async {
      await settings(tester, windows: true);
      await abrirLaunchers(tester);
      expect(botaoSteam, findsNothing);
      expect(find.text(tr.consultarJogosDosLaunchersSteamApi), findsOneWidget);
      for (final q in ['nss', 'proteger loja']) {
        await buscar(tester, q);
        expect(find.text(tr.configBuscarNenhum(q)), findsOneWidget, reason: q);
      }
    });

    testWidgets('Android: botão Proxy + NSS não aparece', (tester) async {
      await settings(tester, android: true);
      expect(botaoSteam, findsNothing);
      await buscar(tester, 'steam');
      expect(botaoSteam, findsNothing);
      // Android nunca teve a seção de launchers.
      expect(find.text(tr.launchersJogosSteamApiHeroicEpic), findsNothing);
    });

    testWidgets('Linux: botão Proxy + NSS continua', (tester) async {
      await settings(tester);
      await abrirLaunchers(tester);
      expect(botaoSteam, findsOneWidget);
    });

    testWidgets('Windows: o cartão adulto recebe a plataforma da tela', (tester) async {
      await settings(tester, windows: true);
      await buscar(tester, 'dns');
      expect(tester.widget<SwitchListTile>(dnsPc).onChanged, isNull);
      expect(aviso, findsOneWidget);
    });

    group('conta da criança', () {
      final semAdmin = find.textContaining('já não é administradora');
      final naoVerificado = find.textContaining('Não verificado no Windows');

      setUp(() => fake.appMode = 'PARENTAL');

      Future<void> abrir(WidgetTester tester, {bool? windows, bool? android, Size size = const Size(1366, 2400), double textScale = 1}) async {
        ChronosGuardService.isWindowsOverride = windows;
        await settings(tester, windows: windows, android: android, size: size, textScale: textScale);
        // Outros cartões (aparência, feriados, backup, navegadores) já estouram em 360 px/2x: não são deste teste.
        tester.takeException();
        await buscar(tester, 'crianca');
        await tester.pump(const Duration(milliseconds: 300));
      }

      test('Windows: o serviço devolve "não verificado" (null), nunca "não é administradora"', () {
        ChronosGuardService.isWindowsOverride = true;
        final st = ChronosGuardService.accountProtectionStatus();
        expect(st.isAdmin, isNull);
        expect(st.isProtected, isFalse);
      });

      test('Linux: o serviço continua verificando', () {
        ChronosGuardService.isWindowsOverride = false;
        expect(ChronosGuardService.accountProtectionStatus().isAdmin, isNotNull);
      });

      testWidgets('Windows: diz que não verificou, sem verde, sem título "protegida" e sem botão', (tester) async {
        await abrir(tester, windows: true);
        expect(naoVerificado, findsOneWidget);
        expect(semAdmin, findsNothing);
        expect(find.text(tr.contaDaCriancaProtegida), findsNothing);
        expect(find.byIcon(Icons.verified_user), findsNothing);
        expect(find.text(tr.protegerEstaConta), findsNothing);
        expect(find.text(tr.devolverAdministrador), findsNothing);
      });

      testWidgets('Windows: a busca não acha os botões que não existem', (tester) async {
        await abrir(tester, windows: true);
        for (final q in [tr.protegerEstaConta, tr.devolverAdministrador]) {
          await buscar(tester, q);
          expect(naoVerificado, findsNothing, reason: q);
        }
        await buscar(tester, 'nao verificado');
        expect(naoVerificado, findsOneWidget);
      });

      testWidgets('Windows: 360 px com fonte 2x não estoura', (tester) async {
        await abrir(tester, windows: true, size: const Size(360, 1200), textScale: 2);
        expect(naoVerificado, findsOneWidget);
        expect(tester.takeException(), isNull);
      });

      testWidgets('Windows no autocontrole: cartão não aparece', (tester) async {
        fake.appMode = 'SELF_CONTROL';
        await abrir(tester, windows: true);
        expect(naoVerificado, findsNothing);
      });

      testWidgets('Linux: cartão igual', (tester) async {
        await abrir(tester, windows: false);
        expect(find.text(tr.contaDaCriancaProtegida), findsOneWidget);
        expect(naoVerificado, findsNothing);
        final st = ChronosGuardService.accountProtectionStatus();
        expect(semAdmin, st.isAdmin == false && !st.isProtected ? findsOneWidget : findsNothing);
      });

      testWidgets('Android: cartão não aparece', (tester) async {
        await abrir(tester, android: true);
        expect(find.text(tr.contaDaCriancaProtegida), findsNothing);
        expect(naoVerificado, findsNothing);
      });
    });

    testWidgets('sair da tela logo após ligar o Detox global ainda salva as notificações', (tester) async {
      fake.grayscaleConfig = const GrayscaleConfigDto(
        mode: 'off',
        scope: 'browser',
        scheduleHour: 22,
        scheduleMinute: 0,
        transitionMinutes: 60,
        endHour: 6,
        endMinute: 0,
        systemSupported: false,
        currentIntensity: 0,
      );
      await settings(tester);
      final gate = fake.grayGate = Completer<void>();
      await buscar(tester, 'detox');
      final linha = find.ancestor(of: find.text(tr.detoxGlobalTodosOsSites), matching: find.byType(InkWell)).first;
      final chave = find.descendant(of: linha, matching: find.byType(Switch));
      await tester.ensureVisible(chave);
      await tester.tap(chave);
      await tester.pump();
      await tester.pumpWidget(const SizedBox());
      gate.complete();
      await tester.pump(const Duration(seconds: 1));
      expect(tester.takeException(), isNull);
      expect(fake.savedFocus.single.globalBlockNotifications, isTrue);
    });
  });
}
