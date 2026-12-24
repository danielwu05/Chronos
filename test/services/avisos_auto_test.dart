// ============================================================================
// PARTE 1: AVISOS (S4-11, S4-12, S4-13, REMIND-1/2)
// Casos projetados com fronteiras e relógio falso (nunca DateTime.now() real):
//
// 1) S4-11 (alerta da família avisa 1x mesmo reabrindo; sem histórico antigo na 1ª abertura),
//    S4-12 (>3 alertas de uma vez viram 1 aviso só),
//    S4-13 (relatório semanal 1x por segunda-feira e por filho):
//    -> LIMITAÇÃO / NÃO TESTÁVEL EM DART PURO: a lógica está no núcleo Rust
//       (`sync::guardian::take_notifications`), chamada por
//       `_ChronosAppState._dispatchParentalNotifications` em `lib/main.dart:246-264`,
//       que não aceita fonte falsa de `takeParentalNotifications` nem relógio falso.
//       Mantidos com `skip` conforme regra 4 (não alterar o app).
//
// 2) REMIND-1/2 (lembretes 15/5/1 min e esgotado; sem repetir entre app e 2º plano):
//    Tabela de fronteiras em `NotificationService.checkSession` (relógio falso):
//    - cota 3600s (60m):
//      * rem=901s (16m) -> 0 avisos
//      * rem=900s (15m) -> 1 aviso ('normal', contém '15')
//      * rem=840s (14m) -> 0 novos avisos (15m já avisado)
//      * rem=301s (6m)  -> 0 novos avisos
//      * rem=300s (5m)  -> 1 aviso ('normal', contém '5')
//      * rem=61s  (2m)  -> 0 novos avisos
//      * rem=60s  (1m)  -> 1 aviso ('critical', contém '1')
//      * rem=0s   (fim) -> 1 aviso ('critical', esgotado)
//    - cota 900s (15m): rem=900s -> 0 (limiar 15 >= cota); rem=300s -> 1 ('5'); rem=60s -> 1 ('1')
//    - cota 300s (5m):  rem=300s -> 0 (limiares 15/5 >= cota); rem=60s -> 1 ('1')
//    - cota 60s  (1m):  rem=60s  -> 0 (limiares 15/5/1 >= cota); rem=0s -> 1 (esgotado)
//
//    Laço de combinações app + 2º plano (`AndroidEnforcementService`) com relógio falso:
//    - `deltaSecs` in [0, 14, 15, 30] entre `checkSession` (app) e
//      `dispatchQuotaReminderEvents` / `tick()` (2º plano) no mesmo `entityId`:
//      * delta < 15s (0s, 14s): deduplicado pela janela de 15s e `tag: 'quota:<id>'` -> total 1 aviso.
//      * delta >= 15s (15s, 30s) com evento `percent` nos mesmos `remMins` no mesmo dia:
//        suprimido por `_wasMinutesNotifiedToday` -> total 1 aviso.
//      * delta >= 15s (15s) com evento `minutes` de outro limiar (ex.: 5m): envia -> total 2 avisos.
//    - `seedQuotaReminderCursor`: eventos antigos na 1ª abertura não disparam.
//    - Virada de dia (+24h + resetSession): limiares voltam a avisar.
// ============================================================================

import 'dart:async';

import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

class _SentNotice {
  final String title;
  final String body;
  final String urgency;
  final String? tag;

  _SentNotice({
    required this.title,
    required this.body,
    required this.urgency,
    required this.tag,
  });
}

class _FakePlatform extends PlatformServices {
  final List<_SentNotice> sent = [];

  @override
  String get name => 'fake';

  @override
  Future<bool> sendNotification({
    required String title,
    required String body,
    String urgency = 'normal',
    int expireTimeMs = 5000,
    String appName = 'Chronos Focus',
    String? tag,
    String? actionLabel,
    FutureOr<void> Function()? onAction,
  }) async {
    sent.add(_SentNotice(title: title, body: body, urgency: urgency, tag: tag));
    return true;
  }

  @override
  Future<bool> isDoNotDisturbOn() async => false;

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

QuotaReminderEventDto _quotaEvent({
  required int seq,
  required String entityId,
  required String displayName,
  required String kind,
  required int value,
  required int remainingSeconds,
  required int dailyQuotaSeconds,
  String level = 'warning',
}) {
  return QuotaReminderEventDto(
    seq: seq,
    entityId: entityId,
    displayName: displayName,
    thresholdKey: '$kind:$value',
    kind: kind,
    value: value,
    level: level,
    remainingSeconds: remainingSeconds,
    consumedSeconds: dailyQuotaSeconds - remainingSeconds,
    dailyQuotaSeconds: dailyQuotaSeconds,
    atMs: 1766500000000 + seq * 1000,
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const androidChannel = MethodChannel(AndroidPlatformServices.channelName);
  late _FakePlatform fakePlatform;
  late NotificationService service;
  late DateTime fakeNow;

  setUp(() {
    appLocale.value = const Locale('pt');
    fakeNow = DateTime.utc(2026, 12, 21, 10, 0, 0);
    fakePlatform = _FakePlatform();
    PlatformServices.setTestOverride(fakePlatform);
    service = NotificationService();
    service.resetAll();
    service.setNowForTest(() => fakeNow);
    service.focusSilencingActive = false;

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(androidChannel, (MethodCall call) async {
      switch (call.method) {
        case 'getForegroundApp':
          return null;
        case 'getForegroundSite':
          return null;
        case 'getPermissionsStatus':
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
        case 'isDnsVpnRunning':
          return false;
        case 'getPendingSystemTimeChanged':
          return false;
        case 'consumeA11yReturnPenalty':
          return false;
        case 'consumePendingTamperEvents':
          return const <Map<String, dynamic>>[];
        case 'isScreenInUse':
          return true;
        default:
          return true;
      }
    });
  });

  tearDown(() {
    service.setNowForTest(null);
    service.resetAll();
    PlatformServices.setTestOverride(null);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(androidChannel, null);
  });

  group('S4-11/S4-12/S4-13 alertas da família e relatório semanal', () {
    test(
      'S4-11: cada alerta avisa uma vez e ignora histórico antigo na 1ª abertura',
      () {},
      skip:
          'LIMITAÇÃO: lógica em Rust (take_parental_notifications); lib/main.dart:246-264 não aceita fonte nem relógio falso',
    );

    test(
      'S4-12: mais de 3 alertas de uma vez viram um aviso só',
      () {},
      skip:
          'LIMITAÇÃO: lógica em Rust (take_parental_notifications); lib/main.dart:246-264 não aceita fonte nem relógio falso',
    );

    test(
      'S4-13: relatório semanal dispara uma vez por segunda-feira e por filho',
      () {},
      skip:
          'LIMITAÇÃO: lógica em Rust (take_parental_notifications); lib/main.dart:246-264 não aceita fonte nem relógio falso',
    );
  });

  group('REMIND-1/2 tabela de fronteiras 15/5/1 min', () {
    test('fronteiras de tempo restante em cotas de 60, 15, 5 e 1 min', () async {
      final cases = <({
        String id,
        int limitSec,
        List<({int remSec, int expectedNew, String? urgency, String? contains})> steps,
      })>[
        (
          id: 'cota_60m',
          limitSec: 3600,
          steps: [
            (remSec: 901, expectedNew: 0, urgency: null, contains: null),
            (remSec: 900, expectedNew: 1, urgency: 'normal', contains: '15'),
            (remSec: 840, expectedNew: 0, urgency: null, contains: null),
            (remSec: 301, expectedNew: 0, urgency: null, contains: null),
            (remSec: 300, expectedNew: 1, urgency: 'normal', contains: '5'),
            (remSec: 61, expectedNew: 0, urgency: null, contains: null),
            (remSec: 60, expectedNew: 1, urgency: 'critical', contains: '1'),
            (remSec: 0, expectedNew: 1, urgency: 'critical', contains: null),
          ],
        ),
        (
          id: 'cota_15m',
          limitSec: 900,
          steps: [
            (remSec: 900, expectedNew: 0, urgency: null, contains: null),
            (remSec: 300, expectedNew: 1, urgency: 'normal', contains: '5'),
            (remSec: 60, expectedNew: 1, urgency: 'critical', contains: '1'),
          ],
        ),
        (
          id: 'cota_5m',
          limitSec: 300,
          steps: [
            (remSec: 300, expectedNew: 0, urgency: null, contains: null),
            (remSec: 60, expectedNew: 1, urgency: 'critical', contains: '1'),
          ],
        ),
        (
          id: 'cota_1m',
          limitSec: 60,
          steps: [
            (remSec: 60, expectedNew: 0, urgency: null, contains: null),
            (remSec: 0, expectedNew: 1, urgency: 'critical', contains: null),
          ],
        ),
      ];

      for (final c in cases) {
        service.resetAll();
        fakePlatform.sent.clear();
        for (final step in c.steps) {
          final before = fakePlatform.sent.length;
          fakeNow = fakeNow.add(const Duration(seconds: 20));
          service.checkSession({
            'entity_id': c.id,
            'display_name': 'YouTube',
            'daily_quota_seconds': c.limitSec,
            'consumed_seconds': c.limitSec - step.remSec,
            'remaining_seconds': step.remSec,
            'notify_mode': 'remaining',
            'is_active_now': true,
          });
          await pumpEventQueue();
          final added = fakePlatform.sent.sublist(before);
          expect(
            added,
            hasLength(step.expectedNew),
            reason: '${c.id} rem=${step.remSec}',
          );
          if (step.expectedNew == 1) {
            expect(added.single.urgency, step.urgency, reason: '${c.id} rem=${step.remSec}');
            if (step.contains != null) {
              expect(
                added.single.body,
                contains(step.contains!),
                reason: '${c.id} rem=${step.remSec}',
              );
            }
          }
        }
      }
    });
  });

  group('REMIND-1/2 deduplicação app × 2º plano (AndroidEnforcementService)', () {
    test('laço de combinações deltaSecs e canal sem repetir entre app e 2º plano', () async {
      for (final deltaSecs in [0, 14, 15, 30]) {
        service.resetAll();
        fakePlatform.sent.clear();
        fakeNow = DateTime.utc(2026, 12, 21, 10, 0, 0);

        final entityId = 'rule_delta_$deltaSecs';

        // 1. App (UI) dispara checkSession aos 15 min restantes
        service.checkSession({
          'entity_id': entityId,
          'display_name': 'Instagram',
          'daily_quota_seconds': 3600,
          'consumed_seconds': 2700,
          'remaining_seconds': 900,
          'notify_mode': 'remaining',
          'is_active_now': true,
        });
        await pumpEventQueue();
        expect(fakePlatform.sent, hasLength(1), reason: 'delta=$deltaSecs após checkSession');

        // 2. Avança o relógio falso e roda o 2º plano (AndroidEnforcementService)
        fakeNow = fakeNow.add(Duration(seconds: deltaSecs));
        var seq = 1;
        final enforcement = AndroidEnforcementService(
          notificationService: service,
          now: () => fakeNow,
          localizations: () => tr,
          hasLoadedRulesSnapshotFn: () async => true,
          getRulesFn: () async => const [],
          getAdultFilterFn: () => const AdultFilterDto(
            enabled: false,
            useDomainList: true,
            safeSearch: true,
            logAttempts: false,
            allowlist: [],
            dnsProtection: false,
            dnsProvider: 'cloudflare',
            imageAi: false,
            screenAi: false,
            screenMode: 'cover',
            screenSensitivity: 'balanced',
            screenThresholdPorn: 0.50,
            screenThresholdHentai: 0.50,
            screenThresholdSexy: 0.60,
            screenThresholdCombined: 0.70,
            parentalForced: false,
            domainListSize: 0,
          ),
          getAdultDomainListPathFn: () => null,
          evaluateForegroundFn: (identity) async => ForegroundDecisionDto(
            identity: identity,
            isBlocked: false,
            isWhitelisted: false,
            matchedEntityId: entityId,
            displayName: 'Instagram',
            reason: '',
            remainingSeconds: 900,
            dailyQuotaSeconds: 3600,
            consumedSeconds: 2700,
            breathSeconds: 0,
            requiresBreath: false,
          ),
          evaluateQuotaRemindersFn: ({
            required entityId,
            required displayName,
            required dailyQuotaSeconds,
            required consumedSeconds,
            required remainingSeconds,
          }) async =>
              [
            _quotaEvent(
              seq: seq++,
              entityId: entityId,
              displayName: displayName,
              kind: 'percent',
              value: 75,
              remainingSeconds: remainingSeconds,
              dailyQuotaSeconds: dailyQuotaSeconds,
            ),
          ],
          startLocalApiServerWithTokenFn: (_) async => true,
        );

        await enforcement.handleForegroundApp('com.instagram.android');
        await enforcement.tick();
        await pumpEventQueue();

        // Mesmo fora dos 15s, 'percent' nos mesmos 15m do mesmo dia é suprimido.
        final quotaSentAfterBg =
            fakePlatform.sent.where((n) => n.tag == 'quota:$entityId').toList();
        expect(
          quotaSentAfterBg,
          hasLength(1),
          reason: 'delta=$deltaSecs não deve repetir 15m entre app e 2º plano',
        );

        // 3. Outro limiar em 'minutes' (5 min) só dispara se delta >= 15s
        await service.dispatchQuotaReminderEvents([
          _quotaEvent(
            seq: seq++,
            entityId: entityId,
            displayName: 'Instagram',
            kind: 'minutes',
            value: 5,
            remainingSeconds: 300,
            dailyQuotaSeconds: 3600,
          ),
        ]);
        await pumpEventQueue();
        final expectedAfter5m = deltaSecs < 15 ? 1 : 2;
        final quotaSentAfter5m =
            fakePlatform.sent.where((n) => n.tag == 'quota:$entityId').toList();
        expect(
          quotaSentAfter5m,
          hasLength(expectedAfter5m),
          reason: 'delta=$deltaSecs limiar 5m',
        );
      }
    });

    test('seedQuotaReminderCursor ignora eventos antigos e virada de dia libera novamente', () async {
      service.seedQuotaReminderCursor([
        _quotaEvent(
          seq: 10,
          entityId: 'yt',
          displayName: 'YouTube',
          kind: 'minutes',
          value: 15,
          remainingSeconds: 900,
          dailyQuotaSeconds: 3600,
        ),
      ]);

      // Evento antigo (seq <= 10) é ignorado
      await service.dispatchQuotaReminderEvents([
        _quotaEvent(
          seq: 10,
          entityId: 'yt',
          displayName: 'YouTube',
          kind: 'minutes',
          value: 15,
          remainingSeconds: 900,
          dailyQuotaSeconds: 3600,
        ),
      ]);
      expect(fakePlatform.sent, isEmpty);

      // Evento novo (seq 11) dispara
      await service.dispatchQuotaReminderEvents([
        _quotaEvent(
          seq: 11,
          entityId: 'yt',
          displayName: 'YouTube',
          kind: 'minutes',
          value: 15,
          remainingSeconds: 900,
          dailyQuotaSeconds: 3600,
        ),
      ]);
      expect(fakePlatform.sent, hasLength(1));

      // Virada de dia (+24h) + resetSession libera novo aviso de 15m
      fakeNow = fakeNow.add(const Duration(hours: 24));
      service.resetSession('yt');
      await service.dispatchQuotaReminderEvents([
        _quotaEvent(
          seq: 12,
          entityId: 'yt',
          displayName: 'YouTube',
          kind: 'minutes',
          value: 15,
          remainingSeconds: 900,
          dailyQuotaSeconds: 3600,
        ),
      ]);
      expect(fakePlatform.sent, hasLength(2));
    });
  });
}
