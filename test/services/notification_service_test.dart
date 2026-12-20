import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel(AndroidPlatformServices.channelName);
  late List<MethodCall> calls;

  setUp(() {
    calls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (MethodCall call) async {
      calls.add(call);
      if (call.method == 'sendNotification') return true;
      if (call.method == 'isDoNotDisturbOn') return false;
      return null;
    });
    PlatformServices.setTestOverride(AndroidPlatformServices());
    NotificationService().resetAll();
  });

  tearDown(() {
    PlatformServices.setTestOverride(null);
    NotificationService().resetAll();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
  });

  test('NotificationService routes alerts through AndroidPlatformServices and deduplicates recent sends', () async {
    final notif = NotificationService();

    await notif.sendNotification(
      title: 'Modo Foco (Pomodoro)',
      body: 'Foco do ciclo 1 de 4: tudo bloqueado.',
    );
    expect(calls, hasLength(1));

    // Duplicate within dedupe window must be suppressed.
    await notif.sendNotificationIfNotRecent(
      title: 'Modo Foco (Pomodoro)',
      body: 'Foco do ciclo 1 de 4: tudo bloqueado.',
      dedupeWindow: const Duration(seconds: 3),
    );
    expect(calls, hasLength(1));

    // Different message goes through.
    await notif.notifyAntiCheatAlert(
      title: 'Chronos Anti-Burla',
      body: 'Tentativa de desativar proteção detectada.',
    );
    expect(calls, hasLength(2));
    expect((calls.last.arguments as Map)['urgency'], 'critical');
    expect((calls.last.arguments as Map)['tag'], 'anticheat');

    // Monitoring notification passes app name and deterministic rule tag.
    notif.notifyAppStartedMonitoring(
      appName: 'Clock',
      sessionName: 'Focus session',
      sessionId: 'focus_session',
    );
    await pumpEventQueue();
    expect(calls, hasLength(3));
    expect((calls.last.arguments as Map)['tag'], 'monitor:focus_session');
    expect((calls.last.arguments as Map)['body'], contains('Clock'));
    expect((calls.last.arguments as Map)['body'], contains('Focus session'));
  });
}
