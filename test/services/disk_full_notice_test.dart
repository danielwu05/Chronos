import 'dart:async';

import 'package:chronos_app/main.dart' show checkDiskFullNotice;
import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

class _SentNotice {
  final String title;
  final String body;
  _SentNotice(this.title, this.body);
}

class _FakePlatform extends PlatformServices {
  final List<_SentNotice> sent = [];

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
    sent.add(_SentNotice(title, body));
    return true;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late _FakePlatform fakePlatform;
  late NotificationService notif;

  setUp(() {
    appLocale.value = const Locale('pt');
    fakePlatform = _FakePlatform();
    PlatformServices.setTestOverride(fakePlatform);
    notif = NotificationService();
    notif.resetAll();
    notif.focusSilencingActive = false;
  });

  tearDown(() {
    PlatformServices.setTestOverride(null);
  });

  test('desktop checkDiskFullNotice envia 1 notificacao quando true e nenhuma quando false', () async {
    var pending = false;
    await checkDiskFullNotice(
      takeNotice: () => pending,
      notificationService: notif,
    );
    expect(fakePlatform.sent, isEmpty);

    pending = true;
    await checkDiskFullNotice(
      takeNotice: () {
        final v = pending;
        pending = false;
        return v;
      },
      notificationService: notif,
    );
    expect(fakePlatform.sent.length, 1);
    expect(fakePlatform.sent.single.title, 'Chronos');
    expect(
      fakePlatform.sent.single.body,
      'Sem espaço no disco: o Chronos continua contando seu uso.',
    );
  });

  test('checkDiskFullNotice ignora foco silenciado (bypassFocusSilence: true)', () async {
    notif.focusSilencingActive = true;
    await checkDiskFullNotice(
      takeNotice: () => true,
      notificationService: notif,
    );
    expect(fakePlatform.sent.length, 1);
    expect(fakePlatform.sent.single.title, 'Chronos');
    expect(
      fakePlatform.sent.single.body,
      'Sem espaço no disco: o Chronos continua contando seu uso.',
    );
  });

  test('AndroidEnforcementService envia notificacao disk_full quando takeDiskFullNoticeFn retorna true', () async {
    notif.focusSilencingActive = true;
    var pending = true;
    var clock = DateTime.utc(2026, 12, 11, 14, 0, 0);
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      notificationService: notif,
      now: () => clock,
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async => ForegroundDecisionDto(
        identity: id,
        isBlocked: false,
        isWhitelisted: false,
        matchedEntityId: 'r_df',
        displayName: 'App DF',
        reason: '',
        customReason: null,
        secondsUntilUnlock: null,
        remainingSeconds: 600,
        dailyQuotaSeconds: 600,
        consumedSeconds: 0,
        breathSeconds: 0,
        requiresBreath: false,
        breathGraceUntilUtc: null,
      ),
      recordUsageIntervalFn: (_, _, _) async => true,
      evaluateQuotaRemindersFn: ({
        required entityId,
        required displayName,
        required dailyQuotaSeconds,
        required consumedSeconds,
        required remainingSeconds,
      }) async =>
          const [],
      takeDiskFullNoticeFn: () {
        final v = pending;
        pending = false;
        return v;
      },
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    await service.handleForegroundApp('com.example.df');
    clock = clock.add(const Duration(seconds: 1));
    await service.tick();
    await pumpEventQueue();

    final dfNotices = fakePlatform.sent
        .where((n) => n.body == 'Sem espaço no disco: o Chronos continua contando seu uso.')
        .toList();
    expect(dfNotices.length, 1);
    expect(dfNotices.single.title, 'Chronos');

    // Proximo tick com false -> nenhuma nova notificacao
    clock = clock.add(const Duration(seconds: 1));
    await service.tick();
    await pumpEventQueue();
    final dfNoticesAfter = fakePlatform.sent
        .where((n) => n.body == 'Sem espaço no disco: o Chronos continua contando seu uso.')
        .toList();
    expect(dfNoticesAfter.length, 1);

    await service.stop();
  });
}
