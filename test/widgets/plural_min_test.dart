import 'dart:async';
import 'dart:ui';

import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:flutter_test/flutter_test.dart';

class _FakePlatformServices extends PlatformServices {
  final List<String> bodies = [];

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
    bodies.add(body);
    return true;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  late Locale previousLocale;

  setUp(() {
    previousLocale = appLocale.value;
    setAppLanguageCode('pt-BR');
  });

  tearDown(() {
    appLocale.value = previousLocale;
  });

  group('formatReadableTime (pt)', () {
    test('singular e plural para minutos e horas', () {
      expect(formatReadableTime(1), '1 minuto');
      expect(formatReadableTime(2), '2 minutos');
      expect(formatReadableTime(59), '59 minutos');
      expect(formatReadableTime(60), '1 hora');
      expect(formatReadableTime(120), '2 horas');
      expect(formatReadableTime(61), '1 h 1 min');
      expect(formatReadableTime(0), '0 minutos');
    });
  });

  group('lembrete de cota (pt)', () {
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
      PlatformServices.setTestOverride(null);
    });

    test('remMins 1 usa singular e 5 usa plural', () async {
      await service.dispatchQuotaReminderEvents([
        QuotaReminderEventDto(
          seq: 1,
          entityId: 'e1',
          displayName: 'YouTube',
          thresholdKey: 'min:1',
          kind: 'minutes',
          value: 1,
          level: 'danger',
          remainingSeconds: 60,
          consumedSeconds: 240,
          dailyQuotaSeconds: 300,
          atMs: 1000,
        ),
        QuotaReminderEventDto(
          seq: 2,
          entityId: 'e2',
          displayName: 'Reddit',
          thresholdKey: 'min:5',
          kind: 'minutes',
          value: 5,
          level: 'warning',
          remainingSeconds: 300,
          consumedSeconds: 300,
          dailyQuotaSeconds: 600,
          atMs: 2000,
        ),
      ]);

      expect(fakePlatform.bodies, [
        'Restam apenas 1 minuto de uso hoje.',
        'Restam apenas 5 minutos de uso hoje.',
      ]);
    });

    test('pct com 1 min restante usa singular', () async {
      await service.dispatchQuotaReminderEvents([
        QuotaReminderEventDto(
          seq: 1,
          entityId: 'e3',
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

      expect(fakePlatform.bodies, [
        '95% da cota usada hoje (1 min restante).',
      ]);
    });
  });
}
