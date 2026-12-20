import 'dart:async';

import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/locked_time_format.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:flutter_test/flutter_test.dart';

class _SentNotification {
  final String title;
  final String body;
  final String urgency;
  final String? tag;

  _SentNotification({
    required this.title,
    required this.body,
    required this.urgency,
    required this.tag,
  });
}

class _FakePlatformServices extends PlatformServices {
  final List<_SentNotification> sent = [];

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
    sent.add(_SentNotification(
      title: title,
      body: body,
      urgency: urgency,
      tag: tag,
    ));
    return true;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  late _FakePlatformServices fakePlatform;
  late NotificationService service;

  setUp(() {
    fakePlatform = _FakePlatformServices();
    PlatformServices.setTestOverride(fakePlatform);
    service = NotificationService();
    service.resetAll();
    service.focusSilencingActive = false;
  });

  tearDown(() {
    service.setNowForTest(null);
    PlatformServices.setTestOverride(null);
  });

  Map<String, dynamic> makeSession({
    String id = 's1',
    String name = 'YouTube',
    required int limitSec,
    required int elapsedSec,
    required int remainingSec,
    List<int> thresholds = const [15, 5, 1],
  }) {
    return {
      'id': id,
      'name': name,
      'daily_quota_seconds': limitSec,
      'consumed_seconds': elapsedSec,
      'remaining_seconds': remainingSec,
      'notify_mode': 'remaining',
      'notify_remaining': true,
      'notify_periodic': false,
      'notify_remaining_mins': thresholds,
      'is_active_now': true,
    };
  }

  test('1. Cota 5 min: sem aviso de 15/5; em 59s envia 1 aviso com "1"', () {
    service.checkSession(makeSession(
      limitSec: 300,
      elapsedSec: 0,
      remainingSec: 300,
    ));
    expect(fakePlatform.sent, isEmpty);

    service.checkSession(makeSession(
      limitSec: 300,
      elapsedSec: 241,
      remainingSec: 59,
    ));
    expect(fakePlatform.sent, hasLength(1));
    expect(fakePlatform.sent.single.body, contains('1'));
  });

  test('2. Cota 60 min: salto de 20 min para 4 min envia 1 aviso com "4"', () {
    service.checkSession(makeSession(
      id: 's2',
      limitSec: 3600,
      elapsedSec: 2400,
      remainingSec: 1200,
    ));
    expect(fakePlatform.sent, isEmpty);

    service.checkSession(makeSession(
      id: 's2',
      limitSec: 3600,
      elapsedSec: 3360,
      remainingSec: 240,
    ));
    expect(fakePlatform.sent, hasLength(1));
    expect(fakePlatform.sent.single.body, contains('4'));
  });

  test('3. Cota 60 min: passos normais enviam 15, 5, 1 nessa ordem', () {
    var fakeNow = DateTime(2026, 12, 5, 10, 0, 0);
    service.setNowForTest(() => fakeNow);

    service.checkSession(makeSession(
      id: 's3',
      limitSec: 3600,
      elapsedSec: 2700,
      remainingSec: 900,
    ));
    fakeNow = fakeNow.add(const Duration(minutes: 10));
    service.checkSession(makeSession(
      id: 's3',
      limitSec: 3600,
      elapsedSec: 3300,
      remainingSec: 300,
    ));
    fakeNow = fakeNow.add(const Duration(minutes: 4));
    service.checkSession(makeSession(
      id: 's3',
      limitSec: 3600,
      elapsedSec: 3540,
      remainingSec: 60,
    ));

    expect(fakePlatform.sent, hasLength(3));
    expect(fakePlatform.sent[0].body, contains('15'));
    expect(fakePlatform.sent[1].body, contains('5'));
    expect(fakePlatform.sent[2].body, contains('1'));
  });

  test('4. Lembrete configurável 95% e aviso 1 min no mesmo minuto -> 1 notificação', () async {
    await service.dispatchQuotaReminderEvents([
      QuotaReminderEventDto(
        seq: 1,
        entityId: 's4',
        displayName: 'YouTube',
        thresholdKey: 'pct:95',
        kind: 'percent',
        value: 95,
        level: 'danger',
        remainingSeconds: 50,
        consumedSeconds: 3550,
        dailyQuotaSeconds: 3600,
        atMs: 1000,
      ),
    ]);

    service.checkSession(makeSession(
      id: 's4',
      limitSec: 3600,
      elapsedSec: 3550,
      remainingSec: 50,
    ));

    expect(fakePlatform.sent, hasLength(1));
  });

  test('5. Virada do dia (consumo zera) libera limiares de novo', () {
    var fakeNow = DateTime(2026, 12, 6, 23, 59, 0);
    service.setNowForTest(() => fakeNow);

    service.checkSession(makeSession(
      id: 's5',
      limitSec: 3600,
      elapsedSec: 3540,
      remainingSec: 60,
    ));
    expect(fakePlatform.sent, hasLength(1));

    // Consumo zera (elapsedSec < prevElapsed)
    fakeNow = fakeNow.add(const Duration(minutes: 2));
    service.checkSession(makeSession(
      id: 's5',
      limitSec: 3600,
      elapsedSec: 0,
      remainingSec: 3600,
    ));

    // Novo dia, atinge 15 min restantes
    fakeNow = fakeNow.add(const Duration(minutes: 45));
    service.checkSession(makeSession(
      id: 's5',
      limitSec: 3600,
      elapsedSec: 2700,
      remainingSec: 900,
    ));
    expect(fakePlatform.sent, hasLength(2));
  });

  test('6. Janela 15s, prioridade minutos sobre %, e nada após esgotado', () async {
    var fakeNow = DateTime(2026, 12, 6, 12, 0, 0);
    service.setNowForTest(() => fakeNow);

    // 50% em t=0 e "1 min" em t=80s -> os dois saem (janela é 15s, não 2min).
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 1,
        entityId: 's6a',
        displayName: 'YouTube',
        thresholdKey: 'pct:50',
        kind: 'percent',
        value: 50,
        level: 'info',
        remainingSeconds: 150,
        consumedSeconds: 150,
        dailyQuotaSeconds: 300,
        atMs: 1000,
      ),
    ]);
    fakeNow = fakeNow.add(const Duration(seconds: 80));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 2,
        entityId: 's6a',
        displayName: 'YouTube',
        thresholdKey: 'min:1',
        kind: 'minutes',
        value: 1,
        level: 'danger',
        remainingSeconds: 60,
        consumedSeconds: 240,
        dailyQuotaSeconds: 300,
        atMs: 81000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(2));

    // "1 min" e "80%" em t e t+3s -> só "1 min".
    fakePlatform.sent.clear();
    fakeNow = fakeNow.add(const Duration(seconds: 30));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 3,
        entityId: 's6b',
        displayName: 'YouTube',
        thresholdKey: 'min:1',
        kind: 'minutes',
        value: 1,
        level: 'danger',
        remainingSeconds: 60,
        consumedSeconds: 240,
        dailyQuotaSeconds: 300,
        atMs: 90000,
      ),
    ]);
    fakeNow = fakeNow.add(const Duration(seconds: 3));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 4,
        entityId: 's6b',
        displayName: 'YouTube',
        thresholdKey: 'pct:80',
        kind: 'percent',
        value: 80,
        level: 'warning',
        remainingSeconds: 57,
        consumedSeconds: 243,
        dailyQuotaSeconds: 300,
        atMs: 93000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(1));
    expect(fakePlatform.sent.single.body, contains('1'));
    expect(fakePlatform.sent.single.body, isNot(contains('80%')));

    // Mesmo instante no mesmo lote [pct:80, min:1] -> só "1 min".
    fakePlatform.sent.clear();
    fakeNow = fakeNow.add(const Duration(seconds: 30));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 5,
        entityId: 's6c',
        displayName: 'YouTube',
        thresholdKey: 'pct:80',
        kind: 'percent',
        value: 80,
        level: 'warning',
        remainingSeconds: 60,
        consumedSeconds: 240,
        dailyQuotaSeconds: 300,
        atMs: 123000,
      ),
      const QuotaReminderEventDto(
        seq: 6,
        entityId: 's6c',
        displayName: 'YouTube',
        thresholdKey: 'min:1',
        kind: 'minutes',
        value: 1,
        level: 'danger',
        remainingSeconds: 60,
        consumedSeconds: 240,
        dailyQuotaSeconds: 300,
        atMs: 123000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(1));
    expect(fakePlatform.sent.single.body, contains('1'));
    expect(fakePlatform.sent.single.body, isNot(contains('80%')));

    // "95%" depois de "esgotado" -> nada.
    fakePlatform.sent.clear();
    service.checkSession(makeSession(
      id: 's6d',
      limitSec: 300,
      elapsedSec: 300,
      remainingSec: 0,
    ));
    expect(fakePlatform.sent, hasLength(1)); // esgotado
    fakeNow = fakeNow.add(const Duration(seconds: 30));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 7,
        entityId: 's6d',
        displayName: 'YouTube',
        thresholdKey: 'pct:95',
        kind: 'percent',
        value: 95,
        level: 'danger',
        remainingSeconds: 15,
        consumedSeconds: 285,
        dailyQuotaSeconds: 300,
        atMs: 153000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(1));
  });

  test('7. Evento minutes usa remainingSeconds arredondado para cima, não value', () async {
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 1,
        entityId: 's7',
        displayName: 'YouTube',
        thresholdKey: 'min:5',
        kind: 'minutes',
        value: 5,
        level: 'warning',
        remainingSeconds: 170,
        consumedSeconds: 3430,
        dailyQuotaSeconds: 3600,
        atMs: 1000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(1));
    expect(fakePlatform.sent.single.body, contains('3'));
    expect(fakePlatform.sent.single.body, isNot(contains('5')));
  });

  test('8. REMIND-3: minutos "1 min" em t=0; % 80% com 1 min restante em t=25s -> 2o nao sai', () async {
    var fakeNow = DateTime.utc(2026, 12, 11, 12, 0, 0);
    service.setNowForTest(() => fakeNow);
    debugLockedDayStartUtcOverride = (utcSecs) => (utcSecs ~/ 86400) * 86400;
    addTearDown(() => debugLockedDayStartUtcOverride = null);

    service.checkSession({
      'entity_id': 'r1',
      'display_name': 'YouTube',
      'remaining_seconds': 55,
      'consumed_seconds': 245,
      'daily_quota_seconds': 300,
      'notify_remaining_mins': [15, 5, 1],
    });
    expect(fakePlatform.sent, hasLength(1));

    fakeNow = fakeNow.add(const Duration(seconds: 25));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 1,
        entityId: 'r1',
        displayName: 'YouTube',
        thresholdKey: 'pct:80',
        kind: 'percent',
        value: 80,
        level: 'warning',
        remainingSeconds: 30,
        consumedSeconds: 270,
        dailyQuotaSeconds: 300,
        atMs: 25000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(1));
  });

  test('9. REMIND-3: minutos "1 min" em t=0; % com remMins diferente em t=45s -> sai', () async {
    var fakeNow = DateTime.utc(2026, 12, 11, 12, 0, 0);
    service.setNowForTest(() => fakeNow);
    debugLockedDayStartUtcOverride = (utcSecs) => (utcSecs ~/ 86400) * 86400;
    addTearDown(() => debugLockedDayStartUtcOverride = null);

    service.checkSession({
      'entity_id': 'r2',
      'display_name': 'YouTube',
      'remaining_seconds': 55,
      'consumed_seconds': 245,
      'daily_quota_seconds': 300,
      'notify_remaining_mins': [15, 5, 1],
    });
    expect(fakePlatform.sent, hasLength(1));

    fakeNow = fakeNow.add(const Duration(seconds: 45));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 1,
        entityId: 'r2',
        displayName: 'YouTube',
        thresholdKey: 'pct:80',
        kind: 'percent',
        value: 80,
        level: 'warning',
        remainingSeconds: 90,
        consumedSeconds: 210,
        dailyQuotaSeconds: 300,
        atMs: 45000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(2));
  });

  test('10. REMIND-3: dia seguinte (lockedDayStartUtc) -> "1 min" e 80% voltam a valer', () async {
    var fakeNow = DateTime.utc(2026, 12, 11, 12, 0, 0);
    service.setNowForTest(() => fakeNow);
    debugLockedDayStartUtcOverride = (utcSecs) => (utcSecs ~/ 86400) * 86400;
    addTearDown(() => debugLockedDayStartUtcOverride = null);

    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 1,
        entityId: 'r3',
        displayName: 'YouTube',
        thresholdKey: 'min:1',
        kind: 'minutes',
        value: 1,
        level: 'danger',
        remainingSeconds: 55,
        consumedSeconds: 245,
        dailyQuotaSeconds: 300,
        atMs: 1000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(1));

    // Avança para o dia seguinte no fuso travado
    fakeNow = fakeNow.add(const Duration(days: 1));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 2,
        entityId: 'r3',
        displayName: 'YouTube',
        thresholdKey: 'pct:80',
        kind: 'percent',
        value: 80,
        level: 'warning',
        remainingSeconds: 55,
        consumedSeconds: 245,
        dailyQuotaSeconds: 300,
        atMs: 86401000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(2));
  });

  test('11. REMIND-3: regra diferente com "1 min" -> nao interfere', () async {
    var fakeNow = DateTime.utc(2026, 12, 11, 12, 0, 0);
    service.setNowForTest(() => fakeNow);
    debugLockedDayStartUtcOverride = (utcSecs) => (utcSecs ~/ 86400) * 86400;
    addTearDown(() => debugLockedDayStartUtcOverride = null);

    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 1,
        entityId: 'r4a',
        displayName: 'YouTube',
        thresholdKey: 'min:1',
        kind: 'minutes',
        value: 1,
        level: 'danger',
        remainingSeconds: 55,
        consumedSeconds: 245,
        dailyQuotaSeconds: 300,
        atMs: 1000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(1));

    fakeNow = fakeNow.add(const Duration(seconds: 25));
    await service.dispatchQuotaReminderEvents([
      const QuotaReminderEventDto(
        seq: 2,
        entityId: 'r4b',
        displayName: 'Twitch',
        thresholdKey: 'pct:80',
        kind: 'percent',
        value: 80,
        level: 'warning',
        remainingSeconds: 55,
        consumedSeconds: 245,
        dailyQuotaSeconds: 300,
        atMs: 26000,
      ),
    ]);
    expect(fakePlatform.sent, hasLength(2));
  });
}
