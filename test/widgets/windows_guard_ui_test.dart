import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/platform/windows_logoff_countdown.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:chronos_app/widgets/uninstall_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _wrapApp(Widget child, {Locale locale = const Locale('pt')}) {
  final style = chronosStyleCatalog.first;
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: locale,
    theme: style.toThemeData(Brightness.dark),
    home: Scaffold(body: child),
  );
}

class _FakeWindowsGuardPipe {
  final List<Map<String, dynamic>> requests = [];
  bool running = true;
  bool hostsActive = false;
  int hostsCount = 0;
  List<String> firefoxPolicies = [];
  bool chromeStoreApplied = false;
  bool edgeStoreApplied = false;
  bool contractActive = false;
  String? contractMode;
  int? contractUntilUtc;
  int contractRemainingSeconds = 0;
  int? pendingLogoffSeconds;
  String? storedParentalToken;
  bool failStoreExtensions = false;

  late final WindowsPlatformServices services = WindowsPlatformServices(
    pipeSender: (pipe, line) async {
      expect(pipe, WindowsPlatformServices.guardPipeName);
      final req = jsonDecode(line.trim()) as Map<String, dynamic>;
      requests.add(req);
      switch (req['cmd']) {
        case 'status':
          return jsonEncode({
            'ok': true,
            'status': {
              'running': running,
              'version': '1.4.0',
              'hosts_active': hostsActive,
              'hosts_domains_count': hostsCount,
              'firefox_policies_applied': firefoxPolicies,
              'anti_cheat_active': false,
              'contract_active': contractActive,
              'contract_mode': contractMode,
              'contract_user': 'alice',
              'contract_until_utc': contractUntilUtc,
              'contract_remaining_seconds': contractRemainingSeconds,
              'pending_logoff_seconds': pendingLogoffSeconds,
              'chrome_store_policy_applied': chromeStoreApplied,
              'edge_store_policy_applied': edgeStoreApplied,
            },
          });
        case 'apply_hosts':
          final domains = (req['domains'] as List?)?.cast<String>() ?? const [];
          hostsActive = domains.isNotEmpty;
          hostsCount = domains.length;
          return jsonEncode({
            'ok': true,
            'message': 'hosts applied (${domains.length} entries)',
          });
        case 'apply_firefox_policy':
          final remove = req['remove'] == true;
          firefoxPolicies = remove
              ? []
              : [r'C:\Program Files\Mozilla Firefox\distribution\policies.json'];
          return jsonEncode({
            'ok': true,
            'message': remove ? 'removed Firefox policies' : 'applied Firefox policy',
          });
        case 'apply_store_extensions':
          if (failStoreExtensions) {
            return jsonEncode({
              'ok': false,
              'message': 'store policy error',
            });
          }
          final remove = req['remove'] == true;
          if (req['chrome'] == true) chromeStoreApplied = !remove;
          if (req['edge'] == true) edgeStoreApplied = !remove;
          return jsonEncode({
            'ok': true,
            'message': remove ? 'store policies removed' : 'store policies applied',
          });
        case 'set_incognito':
          return jsonEncode({
            'ok': true,
            'message': req['blocked'] == true ? 'incognito blocked' : 'incognito unblocked',
          });
        case 'set_guest':
          return jsonEncode({
            'ok': true,
            'message': req['blocked'] == true ? 'guest blocked' : 'guest unblocked',
          });
        case 'contract_apply':
          final mode = req['mode']?.toString() ?? 'SELF_CONTROL';
          if (mode == 'PARENTAL') {
            final tok = req['guardian_token']?.toString().trim() ?? '';
            if (tok.isEmpty) {
              return jsonEncode({
                'ok': false,
                'message': 'no modo parental é obrigatório informar o token do responsável',
              });
            }
            storedParentalToken = tok;
          }
          contractActive = true;
          contractMode = mode;
          contractUntilUtc = (req['until_utc'] as num?)?.toInt();
          contractRemainingSeconds = contractUntilUtc == null ? 0 : 3600;
          pendingLogoffSeconds = 60;
          return jsonEncode({
            'ok': true,
            'message': 'contrato aplicado ($mode)',
            'pending_logoff_seconds': 60,
          });
        case 'contract_status':
          return jsonEncode({
            'ok': true,
            'status': {
              'running': running,
              'version': '1.4.0',
              'contract_active': contractActive,
              'contract_mode': contractMode,
              'contract_user': 'alice',
              'contract_until_utc': contractUntilUtc,
              'contract_remaining_seconds': contractRemainingSeconds,
              'pending_logoff_seconds': pendingLogoffSeconds,
              'chrome_store_policy_applied': chromeStoreApplied,
              'edge_store_policy_applied': edgeStoreApplied,
            },
          });
        case 'contract_release':
          final auth = req['authorization']?.toString() ?? '';
          if (contractMode == 'PARENTAL') {
            if (!auth.startsWith('guardian:')) {
              return jsonEncode({
                'ok': false,
                'message': 'liberação recusada: no modo parental exige autorização do responsável',
              });
            }
            final supplied = auth.substring('guardian:'.length).trim();
            if (supplied.isEmpty || supplied != storedParentalToken) {
              return jsonEncode({
                'ok': false,
                'message': 'liberação recusada: token do responsável inválido',
              });
            }
          }
          contractActive = false;
          contractMode = null;
          pendingLogoffSeconds = null;
          storedParentalToken = null;
          return jsonEncode({
            'ok': true,
            'message': 'contrato encerrado para alice',
          });
        case 'run_update':
          return jsonEncode({
            'ok': true,
            'message': 'Atualização iniciada pelo serviço.',
          });
        default:
          return jsonEncode({'ok': false, 'message': 'unknown cmd'});
      }
    },
  );
}

void main() {
  setUp(() {
    setAppLanguageCode('pt-BR');
    ChronosGuardService.isWindowsOverride = true;
    ChronosGuardService.applyAdminContractOverride = null;
    ChronosGuardService.releaseAdminContractOverride = null;
  });

  tearDown(() {
    ChronosGuardService.isWindowsOverride = null;
    ChronosGuardService.windowsServicesOverride = null;
    ChronosGuardService.applyAdminContractOverride = null;
    ChronosGuardService.releaseAdminContractOverride = null;
  });

  group('ChronosGuardService Windows named-pipe routing', () {
    test('routes status, hosts, firefox policy, store extensions, contract, and update via pipe', () async {
      final pipe = _FakeWindowsGuardPipe();
      ChronosGuardService.windowsServicesOverride = pipe.services;

      // 1. Store extensions + Firefox policy + Hosts + Status
      expect((await ChronosGuardService.applyStoreExtensions()).success, isTrue);
      expect(
        (await ChronosGuardService.applyFirefoxPolicy(
          installDirs: [r'C:\Program Files\Mozilla Firefox'],
          blockPrivateBrowsing: true,
        ))
            .success,
        isTrue,
      );
      expect(
        (await ChronosGuardService.applyHosts(['youtube.com', 'x.com'])).success,
        isTrue,
      );

      final st = await ChronosGuardService.checkStatus();
      expect(st.isInstalled, isTrue);
      expect(st.isRunning, isTrue);
      expect(st.isChromeProtected, isTrue);
      expect(st.isEdgeProtected, isTrue);
      expect(st.isFirefoxProtected, isTrue);
      expect(st.hostsActive, isTrue);
      expect(st.hostsDomainsCount, 2);
      expect(st.installedVersion, '1.4.0');
      expect(st.isFullyActive, isTrue);
      expect(await ChronosGuardService.isContractGuardAvailable(), isTrue);

      // 2. Contract SELF_CONTROL lifecycle
      final applyRes = await ChronosGuardService.applyAdminContractWithDetails(
        mode: 'SELF_CONTROL',
        untilUtc: 1900000000,
      );
      expect(applyRes.feedback.success, isTrue);
      expect(applyRes.pendingLogoffSeconds, 60);

      final cSt = await ChronosGuardService.contractStatus();
      expect(cSt.active, isTrue);
      expect(cSt.mode, 'SELF_CONTROL');
      expect(cSt.untilUtc, 1900000000);
      expect(cSt.expired, isFalse);

      expect(
        (await ChronosGuardService.releaseAdminContract(authorization: 'anti-cheat')).success,
        isTrue,
      );
      expect((await ChronosGuardService.contractStatus()).active, isFalse);

      // 3. Contract PARENTAL requires guardian token on apply & release
      final missingTok = await ChronosGuardService.applyAdminContract(mode: 'PARENTAL');
      expect(missingTok.success, isFalse);
      expect(missingTok.message, tr.winTokenResponsavelObrigatorio);

      final pApply = await ChronosGuardService.applyAdminContractWithDetails(
        mode: 'PARENTAL',
        guardianToken: 'segredo-pais',
      );
      expect(pApply.feedback.success, isTrue);
      expect(pApply.pendingLogoffSeconds, 60);

      final wrongRelease = await ChronosGuardService.releaseAdminContract(
        authorization: '',
        guardianToken: 'errado',
      );
      expect(wrongRelease.success, isFalse);
      expect(wrongRelease.message, contains('inválido'));

      final okRelease = await ChronosGuardService.releaseAdminContract(
        authorization: '',
        guardianToken: 'segredo-pais',
      );
      expect(okRelease.success, isTrue);

      // 4. Silent update via guard
      final upd = await ChronosGuardService.runSilentUpdate(
        installerPath: r'C:\Temp\Chronos-Setup-1.4.0.exe',
        manifestJson: '{"version":"1.4.0"}',
        signatureB64: 'SIG',
      );
      expect(upd.success, isTrue);
      expect(
        pipe.requests.any((r) => r['cmd'] == 'run_update'),
        isTrue,
      );
    });

    test('installAndProtectAllBrowsers applies store extensions + Firefox without polkit', () async {
      final pipe = _FakeWindowsGuardPipe();
      ChronosGuardService.windowsServicesOverride = pipe.services;
      final tmpHome = Directory.systemTemp.createTempSync('chronos_w5_browsers_');
      try {
        Directory('${tmpHome.path}/AppData/Roaming/Mozilla/Firefox').createSync(recursive: true);
        final res = await ChronosGuardService.installAndProtectAllBrowsers(
          isAntiCheatActive: true,
          homeOverride: tmpHome.path,
        );
        expect(res.success, isTrue);
        expect(res.polkitUnavailableOrCancelled, isFalse);
        // W-STORE-FORCELIST (18/12): sem loja, Chrome/Edge não ficam "protegidos por política" (a extensão sem pacote é removível;
        // a remoção é detectada pelo relatório da extensão).
        expect(res.guardStatus.isChromeProtected, isFalse);
        expect(res.guardStatus.isEdgeProtected, isFalse);
        expect(res.guardStatus.isFirefoxProtected, isTrue);
        expect(
          pipe.requests.map((r) => r['cmd']),
          containsAll(['apply_store_extensions', 'apply_firefox_policy', 'status']),
        );
        final store = pipe.requests.where((r) => r['cmd'] == 'apply_store_extensions').toList();
        expect(store.every((r) => r['remove'] == true), isTrue, reason: '$store');
      } finally {
        tmpHome.deleteSync(recursive: true);
      }
    });

    test('verifyAntiCheatAndUninstall blocks when active and clears hosts/policies via pipe when off', () async {
      final pipe = _FakeWindowsGuardPipe()
        ..hostsActive = true
        ..hostsCount = 3
        ..chromeStoreApplied = true
        ..edgeStoreApplied = true
        ..firefoxPolicies = [r'C:\Program Files\Mozilla Firefox\distribution\policies.json'];
      ChronosGuardService.windowsServicesOverride = pipe.services;

      final blocked = await ChronosGuardService.verifyAntiCheatAndUninstall(
        antiCheatProvider: () async => const AntiCheatStateDto(
          isActive: true,
          mode: 'CHALLENGE',
          nukeRemainingSeconds: 0,
          challengeText: 'abc',
        ),
      );
      expect(blocked.success, isFalse);
      expect(pipe.requests, isEmpty);

      final removed = await ChronosGuardService.verifyAntiCheatAndUninstall(
        antiCheatProvider: () async => const AntiCheatStateDto(
          isActive: false,
          mode: 'OFF',
          nukeRemainingSeconds: 0,
          challengeText: '',
        ),
      );
      expect(removed.success, isTrue);
      expect(pipe.hostsActive, isFalse);
      expect(pipe.chromeStoreApplied, isFalse);
      expect(pipe.edgeStoreApplied, isFalse);
      expect(pipe.firefoxPolicies, isEmpty);
    });
  });

  group('Windows UI widget flows with mocked pipe', () {
    void setLargeScreen(WidgetTester tester) {
      tester.view.physicalSize = const Size(1280, 960);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);
    }

    testWidgets('AntiCheatDialog on Windows shows Windows texts (no sudo/polkit) and 60s logoff countdown',
        (tester) async {
      setLargeScreen(tester);
      final pipe = _FakeWindowsGuardPipe();
      ChronosGuardService.windowsServicesOverride = pipe.services;
      var enableCalls = 0;

      await tester.pumpWidget(
        _wrapApp(
          AntiCheatDialog(
            onStateChanged: () {},
            isWindowsOverride: true,
            windowsServicesOverride: pipe.services,
            getAntiCheatStateOverride: () async => const AntiCheatStateDto(
              isActive: false,
              mode: 'OFF',
              nukeRemainingSeconds: 0,
              challengeText: '',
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
            enableAntiCheatOverride: ({required mode, nukeSeconds}) async {
              enableCalls++;
              return const ActionFeedback(success: true, message: 'ok');
            },
            installExtensionsOverride: ({required isAntiCheatActive}) async {},
            applyGuestModeBlockOverride: (_) async => null,
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.ativarAntiCheatRestrito));
      await tester.pumpAndSettle();

      // Must show Windows contract wording and NEVER Linux sudo/polkit/wheel wording
      expect(find.text(tr.winContratoAdminDescricaoSelfControl), findsOneWidget);
      expect(find.text(tr.winContratoAdminAvisoLogoff), findsOneWidget);
      expect(find.textContaining('wheel/sudo'), findsNothing);
      expect(find.textContaining('pedirá sua senha'), findsNothing);

      await tester.tap(find.text(tr.entendiAtivar));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 50));

      expect(enableCalls, 1);
      expect(pipe.contractActive, isTrue);
      expect(pipe.contractMode, 'SELF_CONTROL');

      // WindowsContractLogoffDialog with 60s countdown must appear
      expect(find.byType(WindowsContractLogoffDialog), findsOneWidget);
      expect(find.text('Logoff forçado em 60s'), findsOneWidget);

      await tester.pump(const Duration(seconds: 2));
      expect(find.text('Logoff forçado em 58s'), findsOneWidget);

      await tester.tap(find.text(tr.entendi));
      await tester.pumpAndSettle();
      expect(find.byType(WindowsContractLogoffDialog), findsNothing);
    });

    testWidgets('AntiCheatDialog on Windows SELF_CONTROL challenge unlock releases contract via pipe',
        (tester) async {
      setLargeScreen(tester);
      final pipe = _FakeWindowsGuardPipe()
        ..contractActive = true
        ..contractMode = 'SELF_CONTROL';
      ChronosGuardService.windowsServicesOverride = pipe.services;
      var active = true;

      await tester.pumpWidget(
        _wrapApp(
          Builder(
            builder: (context) => ElevatedButton(
              onPressed: () => showDialog<bool>(
                context: context,
                builder: (_) => AntiCheatDialog(
                  onStateChanged: () {},
                  isWindowsOverride: true,
                  windowsServicesOverride: pipe.services,
                  getAntiCheatStateOverride: () async => AntiCheatStateDto(
                    isActive: active,
                    mode: active ? 'CHALLENGE' : 'OFF',
                    nukeRemainingSeconds: 0,
                    challengeText: 'ab',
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
                  disableAntiCheatOverride: ({required verificationToken}) async {
                    active = false;
                    return const ActionFeedback(success: true, message: 'ok');
                  },
                ),
              ),
              child: const Text('open_sc'),
            ),
          ),
        ),
      );
      await tester.tap(find.text('open_sc'));
      await tester.pumpAndSettle();

      await tester.enterText(find.byType(TextField), 'ab');
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.destravarAntiCheat));
      await tester.pumpAndSettle();

      expect(pipe.contractActive, isFalse);
      expect(
        pipe.requests.any(
          (r) => r['cmd'] == 'contract_release' && r['authorization'] == 'anti-cheat',
        ),
        isTrue,
      );
    });

    testWidgets('AntiCheatDialog on Windows PARENTAL requires guardian token on apply and releases with token',
        (tester) async {
      setLargeScreen(tester);
      final pipe = _FakeWindowsGuardPipe();
      ChronosGuardService.windowsServicesOverride = pipe.services;
      var active = false;

      await tester.pumpWidget(
        _wrapApp(
          Builder(
            builder: (context) => ElevatedButton(
              onPressed: () => showDialog<void>(
                context: context,
                builder: (_) => AntiCheatDialog(
                  onStateChanged: () {},
                  isWindowsOverride: true,
                  windowsServicesOverride: pipe.services,
                  getAntiCheatStateOverride: () async => AntiCheatStateDto(
                    isActive: active,
                    mode: active ? 'CHALLENGE' : 'OFF',
                    nukeRemainingSeconds: 0,
                    challengeText: 'ab',
                  ),
                  getOnboardingStateOverride: () async => const OnboardingStateDto(
                    isOnboarded: true,
                    appMode: 'PARENTAL',
                    deviceRole: 'CHILD',
                    deviceId: 'D1',
                    pairingCode: 'P1',
                    isPaired: true,
                    pairingPayloadQr: '',
                  ),
                  enableAntiCheatOverride: ({required mode, nukeSeconds}) async {
                    active = true;
                    return const ActionFeedback(success: true, message: 'ok');
                  },
                  installExtensionsOverride: ({required isAntiCheatActive}) async {},
                  applyGuestModeBlockOverride: (_) async => null,
                ),
              ),
              child: const Text('open_ac'),
            ),
          ),
        ),
      );
      await tester.tap(find.text('open_ac'));
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.ativarAntiCheatRestrito));
      await tester.pumpAndSettle();

      // Try confirming without guardian token -> validation error
      await tester.tap(find.text(tr.entendiAtivar));
      await tester.pumpAndSettle();
      expect(find.text(tr.winTokenResponsavelObrigatorio), findsOneWidget);
      expect(pipe.contractActive, isFalse);

      // Enter guardian token and confirm
      await tester.enterText(
        find.byKey(const ValueKey('parental_apply_token_field')),
        'pais-123',
      );
      await tester.tap(find.text(tr.entendiAtivar));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 50));

      expect(pipe.contractActive, isTrue);
      expect(pipe.contractMode, 'PARENTAL');
      expect(pipe.storedParentalToken, 'pais-123');
      expect(find.byType(WindowsContractLogoffDialog), findsOneWidget);
      await tester.tap(find.text(tr.entendi));
      await tester.pumpAndSettle();

      // Reopen AntiCheatDialog while parental contract is active -> release with wrong then right token
      await tester.tap(find.text('open_ac'));
      await tester.pumpAndSettle();

      expect(find.text(tr.winContratoParentalAtivoTitulo), findsOneWidget);

      await tester.ensureVisible(find.byKey(const ValueKey('parental_release_token_field')));
      await tester.enterText(
        find.byKey(const ValueKey('parental_release_token_field')),
        'errado',
      );
      await tester.ensureVisible(find.byKey(const ValueKey('parental_release_button')));
      await tester.tap(find.byKey(const ValueKey('parental_release_button')));
      await tester.pumpAndSettle();
      expect(find.textContaining('inválido'), findsOneWidget);
      expect(pipe.contractActive, isTrue);

      await tester.ensureVisible(find.byKey(const ValueKey('parental_release_token_field')));
      await tester.enterText(
        find.byKey(const ValueKey('parental_release_token_field')),
        'pais-123',
      );
      await tester.ensureVisible(find.byKey(const ValueKey('parental_release_button')));
      await tester.tap(find.byKey(const ValueKey('parental_release_button')));
      await tester.pumpAndSettle();
      expect(pipe.contractActive, isFalse);
      expect(find.text(tr.winContratoParentalAtivoTitulo), findsNothing);
    });

    testWidgets('showUninstallDialog on Windows shows Windows copy and cleans guard via mocked pipe',
        (tester) async {
      final tmp = Directory.systemTemp.createTempSync('chronos_unins_existing_');
      addTearDown(() => tmp.deleteSync(recursive: true));
      final pipe = _FakeWindowsGuardPipe()
        ..hostsActive = true
        ..hostsCount = 2
        ..chromeStoreApplied = true;
      ChronosGuardService.windowsServicesOverride = pipe.services;
      var launchedUninstaller = false;

      await tester.pumpWidget(
        _wrapApp(
          Builder(
            builder: (context) => ElevatedButton(
              onPressed: () => showUninstallDialog(
                context,
                isWindowsOverride: true,
                windowsServicesOverride: pipe.services,
                dataDirOverride: tmp.path,
                dbPathOverride: '${tmp.path}/chronos.db',
                getAntiCheatStateOverride: () async => const AntiCheatStateDto(
                  isActive: false,
                  mode: 'OFF',
                  nukeRemainingSeconds: 0,
                  challengeText: '',
                ),
                launchWindowsUninstallerOverride: () async {
                  launchedUninstaller = true;
                  return true;
                },
              ),
              child: const Text('uninstall_btn'),
            ),
          ),
        ),
      );
      await tester.tap(find.text('uninstall_btn'));
      await tester.pumpAndSettle();

      expect(find.text(tr.winIstoRemoveOChronosDoComputador), findsOneWidget);
      expect(find.textContaining('pode pedir sua senha'), findsNothing);

      await tester.tap(find.text(tr.desinstalar));
      await tester.pumpAndSettle();

      expect(launchedUninstaller, isTrue);
      expect(pipe.hostsActive, isFalse);
      expect(pipe.chromeStoreApplied, isFalse);
      expect(
        pipe.requests.map((r) => r['cmd']).toList(),
        ['apply_hosts', 'apply_firefox_policy', 'apply_store_extensions', 'set_incognito', 'set_guest'],
      );
    });

    testWidgets('showUninstallDialog Windows mantendo dados grava .uninstalling antes do desinstalador',
        (tester) async {
      final tmp = Directory.systemTemp.createTempSync('chronos_unins_keep_');
      try {
        final dataDir = Directory('${tmp.path}/data')..createSync(recursive: true);
        File('${dataDir.path}/app.json').writeAsStringSync('{"pid":1}');
        final marker = File('${dataDir.path}/.uninstalling');
        var markerExistedWhenLaunched = false;
        String? markerContentWhenLaunched;

        await tester.pumpWidget(
          _wrapApp(
            Builder(
              builder: (context) => ElevatedButton(
                onPressed: () => showUninstallDialog(
                  context,
                  isWindowsOverride: true,
                  dataDirOverride: dataDir.path,
                  dbPathOverride: '${dataDir.path}/chronos.db',
                  getAntiCheatStateOverride: () async => const AntiCheatStateDto(
                    isActive: false,
                    mode: 'OFF',
                    nukeRemainingSeconds: 0,
                    challengeText: '',
                  ),
                  verifyAndUninstallOverride: () async =>
                      const ActionFeedback(success: true, message: 'ok'),
                  launchWindowsUninstallerOverride: () async {
                    markerExistedWhenLaunched = marker.existsSync();
                    if (markerExistedWhenLaunched) {
                      markerContentWhenLaunched = marker.readAsStringSync();
                    }
                    return true;
                  },
                ),
                child: const Text('uninstall_btn'),
              ),
            ),
          ),
        );
        await tester.tap(find.text('uninstall_btn'));
        await tester.pumpAndSettle();
        await tester.tap(find.text(tr.desinstalar));
        await tester.pumpAndSettle();

        expect(markerExistedWhenLaunched, isTrue);
        expect(DateTime.tryParse(markerContentWhenLaunched ?? ''), isNotNull);
        expect(marker.existsSync(), isTrue);
      } finally {
        tmp.deleteSync(recursive: true);
      }
    });

    testWidgets('showUninstallDialog Windows apagando dados remove pasta e nao recria para .uninstalling',
        (tester) async {
      final tmp = Directory.systemTemp.createTempSync('chronos_unins_del_');
      try {
        final dataDir = Directory('${tmp.path}/data')..createSync(recursive: true);
        File('${dataDir.path}/app.json').writeAsStringSync('{"pid":1}');
        final dbFile = File('${tmp.path}/chronos.db')..writeAsStringSync('db');
        var dataDirExistedWhenLaunched = true;

        await tester.pumpWidget(
          _wrapApp(
            Builder(
              builder: (context) => ElevatedButton(
                onPressed: () => showUninstallDialog(
                  context,
                  isWindowsOverride: true,
                  dataDirOverride: dataDir.path,
                  dbPathOverride: dbFile.path,
                  getAntiCheatStateOverride: () async => const AntiCheatStateDto(
                    isActive: false,
                    mode: 'OFF',
                    nukeRemainingSeconds: 0,
                    challengeText: '',
                  ),
                  verifyAndUninstallOverride: () async =>
                      const ActionFeedback(success: true, message: 'ok'),
                  launchWindowsUninstallerOverride: () async {
                    dataDirExistedWhenLaunched = dataDir.existsSync();
                    return true;
                  },
                ),
                child: const Text('uninstall_btn'),
              ),
            ),
          ),
        );
        await tester.tap(find.text('uninstall_btn'));
        await tester.pumpAndSettle();
        await tester.tap(find.text(tr.apagarTambemMeusDados));
        await tester.pumpAndSettle();
        await tester.tap(find.text(tr.desinstalar));
        await tester.pumpAndSettle();

        expect(dbFile.existsSync(), isFalse);
        expect(dataDirExistedWhenLaunched, isFalse);
        expect(dataDir.existsSync(), isFalse);
      } finally {
        if (tmp.existsSync()) tmp.deleteSync(recursive: true);
      }
    });

    testWidgets('showUninstallDialog Windows desinstalador falhou apaga .uninstalling',
        (tester) async {
      final tmp = Directory.systemTemp.createTempSync('chronos_unins_fail_');
      try {
        final dataDir = Directory('${tmp.path}/data')..createSync(recursive: true);
        File('${dataDir.path}/app.json').writeAsStringSync('{"pid":1}');
        final marker = File('${dataDir.path}/.uninstalling');
        var markerExistedWhenLaunched = false;

        await tester.pumpWidget(
          _wrapApp(
            Builder(
              builder: (context) => ElevatedButton(
                onPressed: () => showUninstallDialog(
                  context,
                  isWindowsOverride: true,
                  dataDirOverride: dataDir.path,
                  dbPathOverride: '${dataDir.path}/chronos.db',
                  getAntiCheatStateOverride: () async => const AntiCheatStateDto(
                    isActive: false,
                    mode: 'OFF',
                    nukeRemainingSeconds: 0,
                    challengeText: '',
                  ),
                  verifyAndUninstallOverride: () async =>
                      const ActionFeedback(success: true, message: 'ok'),
                  launchWindowsUninstallerOverride: () async {
                    markerExistedWhenLaunched = marker.existsSync();
                    return false;
                  },
                ),
                child: const Text('uninstall_btn'),
              ),
            ),
          ),
        );
        await tester.tap(find.text('uninstall_btn'));
        await tester.pumpAndSettle();
        await tester.tap(find.text(tr.desinstalar));
        await tester.pumpAndSettle();

        expect(markerExistedWhenLaunched, isTrue);
        expect(marker.existsSync(), isFalse);
      } finally {
        tmp.deleteSync(recursive: true);
      }
    });

    testWidgets('showUninstallDialog Windows com AB ligado nao grava .uninstalling nem chama desinstalador',
        (tester) async {
      final tmp = Directory.systemTemp.createTempSync('chronos_unins_ab_');
      try {
        final dataDir = Directory('${tmp.path}/data')..createSync(recursive: true);
        File('${dataDir.path}/app.json').writeAsStringSync('{"pid":1}');
        final marker = File('${dataDir.path}/.uninstalling');
        var launched = false;

        await tester.pumpWidget(
          _wrapApp(
            Builder(
              builder: (context) => ElevatedButton(
                onPressed: () => showUninstallDialog(
                  context,
                  isWindowsOverride: true,
                  dataDirOverride: dataDir.path,
                  dbPathOverride: '${dataDir.path}/chronos.db',
                  getAntiCheatStateOverride: () async => const AntiCheatStateDto(
                    isActive: false,
                    mode: 'OFF',
                    nukeRemainingSeconds: 0,
                    challengeText: '',
                  ),
                  verifyAndUninstallOverride: () async =>
                      const ActionFeedback(success: false, message: 'AB ativo'),
                  launchWindowsUninstallerOverride: () async {
                    launched = true;
                    return true;
                  },
                ),
                child: const Text('uninstall_btn'),
              ),
            ),
          ),
        );
        await tester.tap(find.text('uninstall_btn'));
        await tester.pumpAndSettle();
        await tester.tap(find.text(tr.desinstalar));
        await tester.pumpAndSettle();

        expect(launched, isFalse);
        expect(marker.existsSync(), isFalse);
        expect(find.text('AB ativo'), findsOneWidget);
        await tester.tap(find.text(tr.cancelar));
        await tester.pumpAndSettle();

        // Also cover getAntiCheatState reporting active before confirmation dialog opens.
        await tester.pumpWidget(
          _wrapApp(
            Builder(
              builder: (context) => ElevatedButton(
                onPressed: () => showUninstallDialog(
                  context,
                  isWindowsOverride: true,
                  dataDirOverride: dataDir.path,
                  dbPathOverride: '${dataDir.path}/chronos.db',
                  getAntiCheatStateOverride: () async => const AntiCheatStateDto(
                    isActive: true,
                    mode: 'CHALLENGE',
                    nukeRemainingSeconds: 0,
                    challengeText: '',
                  ),
                  launchWindowsUninstallerOverride: () async {
                    launched = true;
                    return true;
                  },
                ),
                child: const Text('uninstall_btn_active'),
              ),
            ),
          ),
        );
        await tester.tap(find.text('uninstall_btn_active'));
        await tester.pumpAndSettle();

        expect(find.text(tr.naoEPossivelDesinstalar), findsOneWidget);
        expect(launched, isFalse);
        expect(marker.existsSync(), isFalse);
      } finally {
        tmp.deleteSync(recursive: true);
      }
    });

    testWidgets('showUninstallDialog Windows pasta sem permissao nao impede desinstalacao',
        (tester) async {
      final tmp = Directory.systemTemp.createTempSync('chronos_unins_perm_');
      final dataDir = Directory('${tmp.path}/data')..createSync(recursive: true);
      try {
        File('${dataDir.path}/app.json').writeAsStringSync('{"pid":1}');
        Process.runSync('chmod', ['0555', dataDir.path]);
        var launched = false;

        await tester.pumpWidget(
          _wrapApp(
            Builder(
              builder: (context) => ElevatedButton(
                onPressed: () => showUninstallDialog(
                  context,
                  isWindowsOverride: true,
                  dataDirOverride: dataDir.path,
                  dbPathOverride: '${dataDir.path}/chronos.db',
                  getAntiCheatStateOverride: () async => const AntiCheatStateDto(
                    isActive: false,
                    mode: 'OFF',
                    nukeRemainingSeconds: 0,
                    challengeText: '',
                  ),
                  verifyAndUninstallOverride: () async =>
                      const ActionFeedback(success: true, message: 'ok'),
                  launchWindowsUninstallerOverride: () async {
                    launched = true;
                    return true;
                  },
                ),
                child: const Text('uninstall_btn'),
              ),
            ),
          ),
        );
        await tester.tap(find.text('uninstall_btn'));
        await tester.pumpAndSettle();
        await tester.tap(find.text(tr.desinstalar));
        await tester.pumpAndSettle();

        expect(launched, isTrue);
      } finally {
        Process.runSync('chmod', ['0755', dataDir.path]);
        tmp.deleteSync(recursive: true);
      }
    });

    testWidgets('ManualBrowserFallbackTile & runUnifiedBrowserSetupFlow adapt for Windows without sudo/polkit',
        (tester) async {
      final pipe = _FakeWindowsGuardPipe();
      ChronosGuardService.windowsServicesOverride = pipe.services;
      pipe.failStoreExtensions = true;
      var polkitFallbackCalled = false;
      String? lastFeedback;

      final browsers = [
        DetectedBrowser(
          id: 'chrome',
          name: 'Google Chrome',
          family: 'chromium',
          executable: r'C:\Program Files\Google\Chrome\Application\chrome.exe',
          configDir: r'C:\Users\Alice\AppData\Local\Google\Chrome\User Data',
        ),
        DetectedBrowser(
          id: 'firefox',
          name: 'Firefox',
          family: 'firefox',
          executable: r'C:\Program Files\Mozilla Firefox\firefox.exe',
          configDir: r'C:\Users\Alice\AppData\Roaming\Mozilla\Firefox',
        ),
      ];

      await tester.pumpWidget(
        _wrapApp(
          Builder(
            builder: (context) => Column(
              children: [
                ManualBrowserFallbackTile(
                  browsers: browsers,
                  isWindowsOverride: true,
                  onFeedback: (m, _) => lastFeedback = m,
                  onShowChromeGuide: () {},
                  onShowFirefoxGuide: () {},
                  onShowGuardTerminal: () {},
                ),
                ElevatedButton(
                  onPressed: () => runUnifiedBrowserSetupFlow(
                    context,
                    isAntiCheatActive: false,
                    isWindowsOverride: true,
                    windowsServicesOverride: pipe.services,
                    onRefresh: () async {},
                    onFeedback: (m, _) => lastFeedback = m,
                    onPolkitFallback: () => polkitFallbackCalled = true,
                  ),
                  child: const Text('setup_win'),
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.instalacaoManualFallbackAvancado));
      await tester.pumpAndSettle();

      expect(find.text(tr.winPoliticasAplicadasPeloServico), findsOneWidget);
      expect(find.text(tr.winReaplicarPoliticasServico), findsOneWidget);
      expect(find.text(tr.comandoTerminalGuard), findsNothing);
      expect(find.text(tr.baixarChromeZip), findsNothing);

      // Even when store policy fails on Windows, polkit terminal fallback must NEVER run.
      await tester.tap(find.text('setup_win'));
      await tester.pumpAndSettle();
      expect(polkitFallbackCalled, isFalse);
      expect(lastFeedback, contains('store policy error'));
    });
  });
}
