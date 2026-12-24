import 'dart:io';

import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/browser_extension_guard.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  setUp(() {
    setAppLanguageCode('pt-BR');
  });

  group('shouldCloseBrowserWithoutExtension (pure decision)', () {
    final now = DateTime.utc(2026, 12, 3, 15, 0, 0);

    test('AB off e sem regra parental -> não fecha', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          hasParentalGuardianRule: false,
          browserFamily: 'chrome',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 30)),
        ),
        isFalse,
      );
    });

    test('AB on, relato há 5 s -> não fecha', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'chrome',
          now: now,
          lastReportAt: now.subtract(const Duration(seconds: 5)),
          browserOpenedAt: now.subtract(const Duration(seconds: 60)),
        ),
        isFalse,
      );
    });

    test('AB on, relato há 21 s -> fecha', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'chrome',
          now: now,
          lastReportAt: now.subtract(const Duration(seconds: 21)),
          browserOpenedAt: now.subtract(const Duration(seconds: 60)),
        ),
        isTrue,
      );
    });

    test('nunca relatou e navegador aberto há 10 s -> não fecha (carência)', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 10)),
        ),
        isFalse,
      );
    });

    test('nunca relatou e navegador aberto há 25 s -> fecha', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 25)),
        ),
        isTrue,
      );
    });

    test('relato só do Edge e navegador Chrome -> fecha o Chrome, mantém o Edge', () {
      final edgeReportAt = now.subtract(const Duration(seconds: 3));
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: now,
          lastReportAt: edgeReportAt,
          browserOpenedAt: now.subtract(const Duration(seconds: 40)),
        ),
        isFalse,
      );
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'chrome',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 40)),
        ),
        isTrue,
      );
    });

    test('janela privada sem relato incognito -> fecha; com incognito=true -> não fecha', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: now,
          lastReportAt: now.subtract(const Duration(seconds: 4)),
          browserOpenedAt: now.subtract(const Duration(seconds: 40)),
          isPrivateWindow: true,
          incognitoAllowed: false,
        ),
        isTrue,
      );
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: now,
          lastReportAt: now.subtract(const Duration(seconds: 4)),
          browserOpenedAt: now.subtract(const Duration(seconds: 40)),
          isPrivateWindow: true,
          incognitoAllowed: null,
        ),
        isTrue,
      );
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'edge',
          now: now,
          lastReportAt: now.subtract(const Duration(seconds: 4)),
          browserOpenedAt: now.subtract(const Duration(seconds: 40)),
          isPrivateWindow: true,
          incognitoAllowed: true,
        ),
        isFalse,
      );
    });

    test('instalação do Chronos há 30 s -> não fecha; há 61 s -> fecha', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 45)),
          lastInstallAt: now.subtract(const Duration(seconds: 30)),
        ),
        isFalse,
      );
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 70)),
          lastInstallAt: now.subtract(const Duration(seconds: 61)),
        ),
        isTrue,
      );
    });

    test('relógio voltando (relato no futuro) -> trata como relato recente (não fecha à toa)', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'brave',
          now: now,
          lastReportAt: now.add(const Duration(minutes: 5)),
          browserOpenedAt: now.subtract(const Duration(seconds: 40)),
        ),
        isFalse,
      );
    });

    test('família desconhecida (sem extensão suportada) -> não fecha (CA-17)', () {
      for (final fam in ['', 'opera', 'vivaldi', 'safari', 'unknown']) {
        expect(
          shouldCloseBrowserWithoutExtension(
            antiCheatActive: true,
            browserFamily: fam,
            now: now,
            lastReportAt: null,
            browserOpenedAt: now.subtract(const Duration(minutes: 5)),
          ),
          isFalse,
          reason: 'família $fam não deve fechar',
        );
      }
      for (final supported in ['chrome', 'edge', 'brave', 'chromium', 'firefox']) {
        expect(
          shouldCloseBrowserWithoutExtension(
            antiCheatActive: true,
            browserFamily: supported,
            now: now,
            lastReportAt: null,
            browserOpenedAt: now.subtract(const Duration(seconds: 25)),
          ),
          isTrue,
          reason: 'família suportada $supported deve fechar',
        );
      }
    });

    test('parental com regra do responsável e AB off -> fecha', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          hasParentalGuardianRule: true,
          browserFamily: 'chrome',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 25)),
        ),
        isTrue,
      );
    });

    test('isPrivateBrowserWindowTitle detecta títulos privados de Chrome/Edge/Firefox/Brave', () {
      expect(isPrivateBrowserWindowTitle('New Tab - InPrivate - Microsoft Edge'), isTrue);
      expect(isPrivateBrowserWindowTitle('Nova guia - Navegação privada — Mozilla Firefox'), isTrue);
      expect(isPrivateBrowserWindowTitle('YouTube - Google Chrome (Incognito)'), isTrue);
      expect(isPrivateBrowserWindowTitle('DuckDuckGo — Mozilla Firefox (Private Browsing)'), isTrue);
      expect(isPrivateBrowserWindowTitle('Google - Navegação anônima - Brave'), isTrue);
      expect(isPrivateBrowserWindowTitle('GitHub - Microsoft Edge'), isFalse);
    });

    test('W-BREATH-NOEXT pura: sem extensão, sem AB, em primeiro plano + respiro pendente -> fecha', () {
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          hasParentalGuardianRule: false,
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 21)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isTrue,
      );
      expect(
        shouldCloseBrowserForPendingBreath(
          browserFamily: 'chrome',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 21)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isTrue,
      );
    });

    test('W-BREATH-NOEXT pura: extensão recente, graça instalador, navegador não suportado, 2º plano ou sem respiro -> não fecha', () {
      // Relato recente (5 s) -> não fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'chrome',
          now: now,
          lastReportAt: now.subtract(const Duration(seconds: 5)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isFalse,
      );
      // Graça de instalação (30 s) -> não fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          lastInstallAt: now.subtract(const Duration(seconds: 30)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isFalse,
      );
      // Navegador não suportado -> não fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'opera',
          now: now,
          lastReportAt: null,
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isFalse,
      );
      // Janela em segundo plano -> não fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          isForegroundWindow: false,
          hasPendingBreathSite: true,
        ),
        isFalse,
      );
      // Sem respiro pendente (regra normal com cota) e AB off -> não fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'edge',
          now: now,
          lastReportAt: null,
          isForegroundWindow: true,
          hasPendingBreathSite: false,
        ),
        isFalse,
      );
    });
  });

  group('BrowserExtensionGuard enforcement routine (mock)', () {
    test('fecha navegador sem extensão após 20 s, notifica com botão de reinstalação e dá nova carência ao reabrir', () async {
      var clock = DateTime.utc(2026, 12, 3, 16, 0, 0);
      var openWindows = <OpenBrowserWindowSnapshot>[
        const OpenBrowserWindowSnapshot(
          family: 'edge',
          title: 'Bing - Microsoft Edge',
          pid: 101,
          isPrivate: false,
        ),
      ];
      final closed = <(String, bool)>[];
      final notifications = <({String title, String body, String? actionLabel, Future<void> Function()? onAction})>[];
      final reinstalled = <String>[];

      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => clock,
        isAndroidFn: () => false,
        isEnforcementActiveFn: () async => true,
        getOpenWindowsFn: () async => openWindows,
        getExtensionReportsFn: () async => const {},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (family, {required bool privateOnly}) async {
          closed.add((family, privateOnly));
          openWindows = [];
          return true;
        },
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {
          notifications.add((
            title: title,
            body: body,
            actionLabel: actionLabel,
            onAction: onAction,
          ));
        },
        onReinstallPressedFn: (family) async {
          reinstalled.add(family);
        },
      );

      // t = 0: navegador recém-aberto -> inicia carência de 20 s, não fecha
      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      // t = 15 s: ainda dentro da carência
      clock = clock.add(const Duration(seconds: 15));
      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      // t = 21 s: estourou 20 s sem relato -> fecha processo e notifica com botão
      clock = clock.add(const Duration(seconds: 6));
      await guard.checkAndEnforce();
      expect(closed, [('edge', false)]);
      expect(notifications, hasLength(1));
      expect(
        notifications.single.body,
        'Extensão do Chronos ausente no Microsoft Edge. Reinstale para usar este navegador.',
      );
      expect(notifications.single.actionLabel, isNotNull);
      expect(notifications.single.actionLabel, isNotEmpty);

      // Clicar no botão abre a reinstalação
      await notifications.single.onAction?.call();
      expect(reinstalled, ['edge']);

      // Reabriu o Edge sem extensão após expirar a janela do instalador (61 s depois)
      clock = clock.add(const Duration(seconds: 65));
      openWindows = [
        const OpenBrowserWindowSnapshot(
          family: 'edge',
          title: 'Bing - Microsoft Edge',
          pid: 202,
          isPrivate: false,
        ),
      ];
      // t = 0 da reabertura: não fecha imediatamente (nova carência de 20 s)
      await guard.checkAndEnforce();
      expect(closed, hasLength(1));

      // t = 21 s da reabertura: fecha novamente
      clock = clock.add(const Duration(seconds: 21));
      await guard.checkAndEnforce();
      expect(closed, [('edge', false), ('edge', false)]);
    });

    test('Edge conectado não salva Chrome sem extensão; janela privada sem incognito fecha apenas a janela privada', () async {
      var clock = DateTime.utc(2026, 12, 3, 17, 0, 0);
      var openWindows = <OpenBrowserWindowSnapshot>[
        const OpenBrowserWindowSnapshot(
          family: 'edge',
          title: 'Docs - Microsoft Edge',
          pid: 10,
          isPrivate: false,
        ),
        const OpenBrowserWindowSnapshot(
          family: 'edge',
          title: 'Search - InPrivate - Microsoft Edge',
          pid: 10,
          isPrivate: true,
        ),
        const OpenBrowserWindowSnapshot(
          family: 'chrome',
          title: 'New Tab - Google Chrome',
          pid: 20,
          isPrivate: false,
        ),
      ];
      final closed = <(String, bool)>[];

      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => clock,
        isAndroidFn: () => false,
        isEnforcementActiveFn: () async => true,
        getOpenWindowsFn: () async => openWindows,
        getExtensionReportsFn: () async => {'edge': clock.subtract(const Duration(seconds: 2))},
        getIncognitoAccessFn: () async => {'edge': false},
        closeBrowserFn: (family, {required bool privateOnly}) async {
          closed.add((family, privateOnly));
          openWindows = openWindows
              .where((w) => w.family != family || (privateOnly && !w.isPrivate))
              .toList();
          return true;
        },
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {},
        onReinstallPressedFn: (_) async {},
      );

      // t = 0: Edge tem janela privada com incognito=false -> fecha só a janela privada;
      // Chrome acabou de abrir -> espera 20 s.
      await guard.checkAndEnforce();
      expect(closed, [('edge', true)]);

      // t = 21 s: Chrome continua sem relato -> fecha processo do Chrome.
      clock = clock.add(const Duration(seconds: 21));
      await guard.checkAndEnforce();
      expect(closed, [('edge', true), ('chrome', false)]);
    });

    test('Android nunca executa fechamento de navegador', () async {
      final closed = <(String, bool)>[];
      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => DateTime.utc(2026, 12, 3, 18, 0, 0),
        isAndroidFn: () => true,
        isEnforcementActiveFn: () async => true,
        getOpenWindowsFn: () async => const [
          OpenBrowserWindowSnapshot(family: 'firefox', title: 'Firefox', pid: 1, isPrivate: false),
        ],
        getExtensionReportsFn: () async => const {},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (family, {required bool privateOnly}) async {
          closed.add((family, privateOnly));
          return true;
        },
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {},
        onReinstallPressedFn: (_) async {},
      );

      await guard.checkAndEnforce();
      expect(closed, isEmpty);
    });

    test('instalação/atualização em andamento (janela 60 s) impede fechamento e libera aos 61 s', () async {
      var clock = DateTime.utc(2026, 12, 3, 19, 0, 0);
      final installAt = clock;
      final closed = <(String, bool)>[];
      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => clock,
        isAndroidFn: () => false,
        isEnforcementActiveFn: () async => true,
        getOpenWindowsFn: () async => const [
          OpenBrowserWindowSnapshot(family: 'chrome', title: 'New Tab - Google Chrome', pid: 42, isPrivate: false),
        ],
        getExtensionReportsFn: () async => const {},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (family, {required bool privateOnly}) async {
          closed.add((family, privateOnly));
          return true;
        },
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {},
        onReinstallPressedFn: (_) async {},
        lastInstallAtFn: () => installAt,
      );

      // t = 0: abre navegador
      await guard.checkAndEnforce();
      // t = 30 s: navegador > 20 s sem relato, mas instalação há 30 s -> não fecha
      clock = clock.add(const Duration(seconds: 30));
      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      // t = 61 s: janela de 60 s expirou -> fecha
      clock = clock.add(const Duration(seconds: 31));
      await guard.checkAndEnforce();
      expect(closed, [('chrome', false)]);
    });

    test('WebBlockServer registra contato e permissão incognito por família', () {
      WebBlockServer.clearConnectedBrowsersForTest();
      WebBlockServer.recordExtensionContact(browser: 'edge', version: '1.1.0');
      WebBlockServer.recordExtensionIncognitoAccess(browser: 'edge', allowed: true);
      expect(WebBlockServer.connectedBrowserTimestamps().containsKey('edge'), isTrue);
      expect(WebBlockServer.incognitoAllowedByBrowser()['edge'], isTrue);
      WebBlockServer.recordExtensionIncognitoAccess(browser: 'edge', allowed: false);
      expect(WebBlockServer.incognitoAllowedByBrowser()['edge'], isFalse);
      WebBlockServer.clearConnectedBrowsersForTest();
    });

    test('R1: perfil dev sem CHRONOS_DEV_APPLY_POLICIES=1 + AB on + navegador sem relato há 60 s -> NÃO fecha e não notifica', () async {
      ChronosProfile.isDevOverride = true;
      addTearDown(() => ChronosProfile.isDevOverride = null);

      var clock = DateTime.utc(2026, 12, 3, 20, 0, 0);
      final closed = <(String, bool)>[];
      var notifyCount = 0;

      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => clock,
        isAndroidFn: () => false,
        isEnforcementActiveFn: () async => true,
        getOpenWindowsFn: () async => const [
          OpenBrowserWindowSnapshot(
            family: 'chrome',
            title: 'GitHub - Google Chrome',
            pid: 501,
            isPrivate: false,
          ),
        ],
        getExtensionReportsFn: () async => const {},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (family, {required bool privateOnly}) async {
          closed.add((family, privateOnly));
          return true;
        },
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {
          notifyCount++;
        },
        onReinstallPressedFn: (_) async {},
      );

      await guard.checkAndEnforce();
      clock = clock.add(const Duration(seconds: 60));
      await guard.checkAndEnforce();

      expect(closed, isEmpty);
      expect(notifyCount, 0);
    });

    test('R1: perfil dev com CHRONOS_DEV_APPLY_POLICIES=1 fecha navegador sem extensão após carência; release fecha sem variável', () async {
      expect(
        ChronosProfile.shouldDevApplyPolicies(
          isDevOverride: true,
          env: const {},
        ),
        isFalse,
      );
      expect(
        ChronosProfile.shouldDevApplyPolicies(
          isDevOverride: true,
          env: const {'CHRONOS_DEV_APPLY_POLICIES': '1'},
        ),
        isTrue,
      );
      expect(
        ChronosProfile.shouldDevApplyPolicies(
          isDevOverride: false,
          env: const {},
        ),
        isTrue,
      );

      for (final isDevWithOverride in [true, false]) {
        var clock = DateTime.utc(2026, 12, 3, 20, 10, 0);
        final closed = <(String, bool)>[];
        var notifyCount = 0;

        final guard = BrowserExtensionGuard.forTest(
          nowFn: () => clock,
          isAndroidFn: () => false,
          shouldApplyPoliciesFn: () => ChronosProfile.shouldDevApplyPolicies(
            isDevOverride: isDevWithOverride,
            env: isDevWithOverride
                ? const {'CHRONOS_DEV_APPLY_POLICIES': '1'}
                : const {},
          ),
          isEnforcementActiveFn: () async => true,
          getOpenWindowsFn: () async => const [
            OpenBrowserWindowSnapshot(
              family: 'chrome',
              title: 'GitHub - Google Chrome',
              pid: 502,
              isPrivate: false,
            ),
          ],
          getExtensionReportsFn: () async => const {},
          getIncognitoAccessFn: () async => const {},
          closeBrowserFn: (family, {required bool privateOnly}) async {
            closed.add((family, privateOnly));
            return true;
          },
          sendNotificationFn: ({
            required String title,
            required String body,
            required String urgency,
            String? tag,
            String? actionLabel,
            Future<void> Function()? onAction,
          }) async {
            notifyCount++;
          },
          onReinstallPressedFn: (_) async {},
        );

        await guard.checkAndEnforce();
        expect(closed, isEmpty);
        clock = clock.add(const Duration(seconds: 21));
        await guard.checkAndEnforce();
        expect(closed, [('chrome', false)]);
        expect(notifyCount, 1);
      }
    });

    test('R2: só processo sem janela e sem relato há 5 min -> não fecha nem notifica; quando janela aparece -> carência de 20 s a partir dela', () async {
      var clock = DateTime.utc(2026, 12, 3, 21, 0, 0);
      final staleReport = clock.subtract(const Duration(minutes: 5));
      var openWindows = <OpenBrowserWindowSnapshot>[];
      final closed = <(String, bool)>[];
      var notifyCount = 0;

      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => clock,
        isAndroidFn: () => false,
        isEnforcementActiveFn: () async => true,
        getOpenWindowsFn: () async => openWindows,
        getExtensionReportsFn: () async => {'edge': staleReport},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (family, {required bool privateOnly}) async {
          closed.add((family, privateOnly));
          openWindows = [];
          return true;
        },
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {
          notifyCount++;
        },
        onReinstallPressedFn: (_) async {},
      );

      // Sem janela visível por 5 min (ex.: processo Startup Boost em segundo plano)
      await guard.checkAndEnforce();
      clock = clock.add(const Duration(minutes: 1));
      await guard.checkAndEnforce();
      clock = clock.add(const Duration(minutes: 4));
      await guard.checkAndEnforce();
      expect(closed, isEmpty);
      expect(notifyCount, 0);

      // Primeira janela visível aparece agora: carência de 20 s começa aqui
      openWindows = const [
        OpenBrowserWindowSnapshot(
          family: 'edge',
          title: 'New Tab - Microsoft Edge',
          pid: 601,
          isPrivate: false,
        ),
      ];
      await guard.checkAndEnforce();
      expect(closed, isEmpty);
      expect(notifyCount, 0);

      clock = clock.add(const Duration(seconds: 15));
      await guard.checkAndEnforce();
      expect(closed, isEmpty);
      expect(notifyCount, 0);

      clock = clock.add(const Duration(seconds: 6));
      await guard.checkAndEnforce();
      expect(closed, [('edge', false)]);
      expect(notifyCount, 1);
    });

    test('R2: plataforma sem lista de janelas (lista vazia) -> não fecha nem notifica', () async {
      var clock = DateTime.utc(2026, 12, 3, 21, 30, 0);
      final closed = <(String, bool)>[];
      var notifyCount = 0;

      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => clock,
        isAndroidFn: () => false,
        isEnforcementActiveFn: () async => true,
        getOpenWindowsFn: () async => const [],
        getExtensionReportsFn: () async => const {},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (family, {required bool privateOnly}) async {
          closed.add((family, privateOnly));
          return true;
        },
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {
          notifyCount++;
        },
        onReinstallPressedFn: (_) async {},
      );

      await guard.checkAndEnforce();
      clock = clock.add(const Duration(seconds: 30));
      await guard.checkAndEnforce();
      clock = clock.add(const Duration(minutes: 5));
      await guard.checkAndEnforce();

      expect(closed, isEmpty);
      expect(notifyCount, 0);
    });

    test('W-BREATH-NOEXT 1: sem extensão, sem AB, título "Example Domain — example.net", respiro pendente -> fecha após 20 s com motivo respiro_sem_extensao e notifica', () async {
      BrowserExtensionGuard.resetForTest();
      var clock = DateTime.utc(2026, 12, 11, 22, 0, 0);
      final closedWithReason = <(String, String)>[];
      final notifications = <({String title, String body, String? actionLabel})>[];

      final guard = BrowserExtensionGuard.forTest(
        nowFn: () => clock,
        isAndroidFn: () => false,
        shouldApplyPoliciesFn: () => true,
        isEnforcementActiveFn: () async => false,
        getOpenWindowsFn: () async => const [
          OpenBrowserWindowSnapshot(
            family: 'edge',
            title: 'Example Domain — example.net',
            pid: 701,
            isPrivate: false,
            isForeground: true,
          ),
        ],
        getExtensionReportsFn: () async => const {},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (_, {required bool privateOnly}) async => false,
        closeBrowserWithReasonFn: (family, reason) async {
          closedWithReason.add((family, reason));
          return true;
        },
        hasPendingBreathForTitleFn: (title) async => title == 'Example Domain — example.net',
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {
          notifications.add((title: title, body: body, actionLabel: actionLabel));
        },
        onReinstallPressedFn: (_) async {},
      );

      await guard.checkAndEnforce();
      expect(closedWithReason, isEmpty);

      clock = clock.add(const Duration(seconds: 21));
      await guard.checkAndEnforce();
      expect(closedWithReason, [('edge', 'respiro_sem_extensao')]);
      expect(notifications, hasLength(1));
      expect(
        notifications.single.body,
        'Abra este site num navegador com a extensão do Chronos para fazer o respiro.',
      );
    });

    test('W-BREATH-NOEXT 2..7: graça de respiro válida, extensão recente, regra sem respiro, navegador não suportado, graça instalador, 2º plano -> não fecha', () async {
      final clock = DateTime.utc(2026, 12, 11, 22, 5, 0);

      Future<List<(String, String)>> runScenario({
        List<OpenBrowserWindowSnapshot> windows = const [
          OpenBrowserWindowSnapshot(
            family: 'edge',
            title: 'Example Domain — example.net',
            pid: 702,
            isPrivate: false,
            isForeground: true,
          ),
        ],
        Map<String, DateTime> reports = const {},
        bool pendingBreath = true,
        DateTime? lastInstallAt,
      }) async {
        final closed = <(String, String)>[];
        final guard = BrowserExtensionGuard.forTest(
          nowFn: () => clock,
          isAndroidFn: () => false,
          shouldApplyPoliciesFn: () => true,
          isEnforcementActiveFn: () async => false,
          getOpenWindowsFn: () async => windows,
          getExtensionReportsFn: () async => reports,
          getIncognitoAccessFn: () async => const {},
          closeBrowserFn: (_, {required bool privateOnly}) async => false,
          closeBrowserWithReasonFn: (family, reason) async {
            closed.add((family, reason));
            return true;
          },
          hasPendingBreathForTitleFn: (_) async => pendingBreath,
          sendNotificationFn: ({
            required String title,
            required String body,
            required String urgency,
            String? tag,
            String? actionLabel,
            Future<void> Function()? onAction,
          }) async {},
          onReinstallPressedFn: (_) async {},
          lastInstallAtFn: () => lastInstallAt,
        );
        await guard.checkAndEnforce();
        return closed;
      }

      // 2. Graça de respiro válida (pendingBreath = false)
      expect(await runScenario(pendingBreath: false), isEmpty);
      // 3. Extensão com relatório recente
      expect(
        await runScenario(reports: {'edge': clock.subtract(const Duration(seconds: 5))}),
        isEmpty,
      );
      // 4. Site sem respiro (regra normal com cota) sem AB -> não fecha
      expect(await runScenario(pendingBreath: false), isEmpty);
      // 5. Navegador não suportado -> não fecha
      expect(
        await runScenario(
          windows: const [
            OpenBrowserWindowSnapshot(
              family: 'opera',
              title: 'Example Domain — example.net',
              pid: 703,
              isPrivate: false,
              isForeground: true,
            ),
          ],
        ),
        isEmpty,
      );
      // 6. Dentro da graça do instalador -> não fecha
      expect(
        await runScenario(lastInstallAt: clock.subtract(const Duration(seconds: 30))),
        isEmpty,
      );
      // 7. Janela em segundo plano (não é a da frente) -> não fecha
      expect(
        await runScenario(
          windows: const [
            OpenBrowserWindowSnapshot(
              family: 'edge',
              title: 'Example Domain — example.net',
              pid: 704,
              isPrivate: false,
              isForeground: false,
            ),
          ],
        ),
        isEmpty,
      );
    });
  });

  group('Platform notification action button support', () {
    test('WindowsPlatformServices.buildToastXml includes action button when actionLabel and browserFamily are provided', () {
      final xml = WindowsPlatformServices.buildToastXml(
        title: 'Extensão ausente',
        body: 'Extensão do Chronos ausente no Microsoft Edge.',
        urgency: 'critical',
        actionLabel: 'Reinstalar extensão',
        browserFamily: 'edge',
        isDevOverride: false,
      );
      expect(xml, contains('<actions>'));
      expect(xml, contains('content="Reinstalar extensão"'));
      expect(xml, contains('arguments="chronos-action:reinstall?browser=edge" activationType="protocol"'));
    });

    test('WindowsPlatformServices.sendNotification uses custom protocol activation without http URL or Wait-Event', () async {
      final calls = <(String, List<String>, Map<String, String>?)>[];
      final services = WindowsPlatformServices(
        isDevOverride: true,
        processRunner: (exe, args, {environment}) async {
          calls.add((exe, args, environment));
          if (exe == 'reg.exe' && args.isNotEmpty && args.first == 'query') {
            return ProcessResult(0, 1, '', 'Not found');
          }
          return ProcessResult(0, 0, '', '');
        },
      );
      final ok = await services.sendNotification(
        title: 'Extensão ausente',
        body: 'Extensão do Chronos ausente no Microsoft Edge.',
        urgency: 'critical',
        tag: 'ext-missing:edge',
        actionLabel: 'Reinstalar extensão',
        onAction: () {},
      );
      expect(ok, isTrue);
      final psCall = calls.lastWhere((c) => c.$1 == 'powershell.exe');
      expect(
        psCall.$3?['CHRONOS_NOTIF_XML'],
        contains('arguments="chronos-dev-action:reinstall?browser=edge" activationType="protocol"'),
      );
      expect(psCall.$3?['CHRONOS_NOTIF_XML'], isNot(contains('http://')));
      expect(psCall.$2.last, isNot(contains('Wait-Event')));
    });

    test('LinuxPlatformServices.sendNotification passes --action and invokes onAction when clicked', () async {
      final calls = <(String, List<String>)>[];
      var actionClicked = false;
      final services = LinuxPlatformServices(
        processRunner: (exe, args) async {
          calls.add((exe, args));
          return ProcessResult(0, 0, 'reinstall\n', '');
        },
      );

      final ok = await services.sendNotification(
        title: 'Extensão ausente',
        body: 'Extensão do Chronos ausente no Google Chrome.',
        urgency: 'critical',
        actionLabel: 'Reinstalar extensão',
        onAction: () async {
          actionClicked = true;
        },
      );
      expect(ok, isTrue);
      // Allow the non-blocking action listener future to settle.
      await Future<void>.delayed(Duration.zero);
      expect(calls, hasLength(1));
      expect(calls.single.$2, contains('--action=reinstall=Reinstalar extensão'));
      expect(actionClicked, isTrue);
    });
  });

  group('BREATH-FALSECLOSE (startup grace for pending breath)', () {
    setUp(BrowserExtensionGuard.resetForTest);

    BrowserExtensionGuard buildGuard({
      required DateTime Function() nowFn,
      required Future<List<OpenBrowserWindowSnapshot>> Function() getOpenWindowsFn,
      Future<Map<String, DateTime>> Function()? getExtensionReportsFn,
      Future<bool> Function()? isEnforcementActiveFn,
      Future<bool> Function(String title)? hasPendingBreathForTitleFn,
      required List<(String, String)> closedWithReason,
      List<(String, bool)>? closedAb,
    }) {
      return BrowserExtensionGuard.forTest(
        nowFn: nowFn,
        isAndroidFn: () => false,
        shouldApplyPoliciesFn: () => true,
        isEnforcementActiveFn: isEnforcementActiveFn ?? () async => false,
        getOpenWindowsFn: getOpenWindowsFn,
        getExtensionReportsFn: getExtensionReportsFn ?? () async => const {},
        getIncognitoAccessFn: () async => const {},
        closeBrowserFn: (family, {required bool privateOnly}) async {
          closedAb?.add((family, privateOnly));
          return true;
        },
        closeBrowserWithReasonFn: (family, reason) async {
          closedWithReason.add((family, reason));
          return true;
        },
        hasPendingBreathForTitleFn:
            hasPendingBreathForTitleFn ?? (title) async => title.contains('example.net'),
        sendNotificationFn: ({
          required String title,
          required String body,
          required String urgency,
          String? tag,
          String? actionLabel,
          Future<void> Function()? onAction,
        }) async {},
        onReinstallPressedFn: (_) async {},
      );
    }

    test('1..5, 11, 12 pure decision table for pending breath', () {
      final now = DateTime.utc(2026, 12, 22, 12, 0, 0);

      // 1. Aberto há 5 s, sem relato, respiro pendente -> não fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 5)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isFalse,
      );

      // 2. 19,9 s -> não fecha; 20,1 s -> fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(milliseconds: 19900)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isFalse,
      );
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(milliseconds: 20100)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isTrue,
      );

      // 3. Aberto há 5 s com relato -> não fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: now.subtract(const Duration(seconds: 2)),
          browserOpenedAt: now.subtract(const Duration(seconds: 5)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isFalse,
      );

      // 4. Aberto há 1 h, relato vencido -> fecha
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: now.subtract(const Duration(seconds: 25)),
          browserOpenedAt: now.subtract(const Duration(hours: 1)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isTrue,
      );

      // 5. Relógio para trás/para frente -> sem folga infinita
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.add(const Duration(hours: 1)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isTrue,
      );
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(hours: 1)),
          isForegroundWindow: true,
          hasPendingBreathSite: true,
        ),
        isTrue,
      );

      // 11. AB ligado -> mantém comportamento atual
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 5)),
          isForegroundWindow: false,
          hasPendingBreathSite: false,
        ),
        isFalse,
      );
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: true,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 21)),
          isForegroundWindow: false,
          hasPendingBreathSite: false,
        ),
        isTrue,
      );

      // 12. Navegador fora de foco -> não fecha com AB off
      expect(
        shouldCloseBrowserWithoutExtension(
          antiCheatActive: false,
          browserFamily: 'firefox',
          now: now,
          lastReportAt: null,
          browserOpenedAt: now.subtract(const Duration(seconds: 25)),
          isForegroundWindow: false,
          hasPendingBreathSite: true,
        ),
        isFalse,
      );
    });

    test('5, 6, 7, 8, 9, 10, 12 stateful BrowserExtensionGuard', () async {
      // 6 & 10: Hora de abertura desconhecida / Chronos inicia com navegador já aberto -> folga só uma vez
      var clock = DateTime.utc(2026, 12, 22, 13, 0, 0);
      var windows = <OpenBrowserWindowSnapshot>[
        const OpenBrowserWindowSnapshot(
          family: 'firefox',
          title: 'example.net - Mozilla Firefox',
          pid: 101,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      final closed = <(String, String)>[];
      final guard = buildGuard(
        nowFn: () => clock,
        getOpenWindowsFn: () async => windows,
        closedWithReason: closed,
      );

      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      clock = clock.add(const Duration(milliseconds: 19900));
      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      clock = clock.add(const Duration(milliseconds: 200)); // 20.1 s
      await guard.checkAndEnforce();
      expect(closed, [('firefox', kPendingBreathCloseReason)]);

      // 9. Reabrir 10 s depois -> sem folga (fecha na hora); 61 s depois -> com folga
      windows = const [
        OpenBrowserWindowSnapshot(
          family: 'firefox',
          title: 'example.net - Mozilla Firefox',
          pid: 102,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      clock = clock.add(const Duration(seconds: 10));
      await guard.checkAndEnforce();
      expect(closed, hasLength(2));

      // Fecha de novo, agora espera 61 s antes de reabrir
      windows = const [];
      await guard.checkAndEnforce();
      clock = clock.add(const Duration(seconds: 61));
      windows = const [
        OpenBrowserWindowSnapshot(
          family: 'firefox',
          title: 'example.net - Mozilla Firefox',
          pid: 103,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      await guard.checkAndEnforce();
      expect(closed, hasLength(2)); // ganhou nova folga de 20 s

      clock = clock.add(const Duration(seconds: 21));
      await guard.checkAndEnforce();
      expect(closed, hasLength(3));

      // 7. Aba/janela nova aos 15 s não renova
      BrowserExtensionGuard.resetForTest();
      closed.clear();
      clock = DateTime.utc(2026, 12, 22, 14, 0, 0);
      windows = const [
        OpenBrowserWindowSnapshot(
          family: 'chrome',
          title: 'New Tab - Google Chrome',
          pid: 201,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      clock = clock.add(const Duration(seconds: 15));
      windows = const [
        OpenBrowserWindowSnapshot(
          family: 'chrome',
          title: 'New Tab - Google Chrome',
          pid: 201,
          isPrivate: false,
          isForeground: false,
        ),
        OpenBrowserWindowSnapshot(
          family: 'chrome',
          title: 'example.net - Google Chrome',
          pid: 202,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      // 21 s desde a 1ª janela (apenas 6 s após a 2ª aba) -> fecha!
      clock = clock.add(const Duration(seconds: 6));
      await guard.checkAndEnforce();
      expect(closed, [('chrome', kPendingBreathCloseReason)]);

      // 8. Dois navegadores: cada um com sua hora
      BrowserExtensionGuard.resetForTest();
      closed.clear();
      clock = DateTime.utc(2026, 12, 22, 15, 0, 0);
      windows = const [
        OpenBrowserWindowSnapshot(
          family: 'edge',
          title: 'example.net - Microsoft Edge',
          pid: 301,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      await guard.checkAndEnforce();
      clock = clock.add(const Duration(seconds: 15));
      windows = const [
        OpenBrowserWindowSnapshot(
          family: 'edge',
          title: 'example.net - Microsoft Edge',
          pid: 301,
          isPrivate: false,
          isForeground: true,
        ),
        OpenBrowserWindowSnapshot(
          family: 'firefox',
          title: 'example.net - Mozilla Firefox',
          pid: 302,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      // 21 s do Edge (6 s do Firefox) -> fecha só Edge
      clock = clock.add(const Duration(seconds: 6));
      await guard.checkAndEnforce();
      expect(closed, [('edge', kPendingBreathCloseReason)]);

      // 36 s (21 s do Firefox) -> fecha Firefox
      windows = const [
        OpenBrowserWindowSnapshot(
          family: 'firefox',
          title: 'example.net - Mozilla Firefox',
          pid: 302,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      clock = clock.add(const Duration(seconds: 15));
      await guard.checkAndEnforce();
      expect(closed, [
        ('edge', kPendingBreathCloseReason),
        ('firefox', kPendingBreathCloseReason),
      ]);

      // 5 (stateful). Relógio anda para trás -> sem folga infinita
      BrowserExtensionGuard.resetForTest();
      closed.clear();
      clock = DateTime.utc(2026, 12, 22, 16, 0, 0);
      windows = const [
        OpenBrowserWindowSnapshot(
          family: 'firefox',
          title: 'example.net - Mozilla Firefox',
          pid: 401,
          isPrivate: false,
          isForeground: true,
        ),
      ];
      await guard.checkAndEnforce();
      expect(closed, isEmpty);

      // Relógio volta 1 hora -> no máximo 20 s a partir do novo relógio (nunca 1 h)
      clock = clock.subtract(const Duration(hours: 1));
      await guard.checkAndEnforce();
      clock = clock.add(const Duration(seconds: 21));
      await guard.checkAndEnforce();
      expect(closed, [('firefox', kPendingBreathCloseReason)]);
    });
  });
}
