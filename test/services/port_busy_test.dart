import 'dart:io';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/main.dart' show HomeScreen;
import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/simple.dart' show OnboardingStateDto;
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

void main() {
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));

  setUp(() async {
    PlatformServices.setTestOverride(
      LinuxPlatformServices(
        processRunner: (_, _) async => ProcessResult(0, 1, '', ''),
      ),
    );
    await WebBlockServer.stop();
    WebBlockServer.notifyPortBusyForTest = (_) async {};
  });

  tearDown(() async {
    PlatformServices.setTestOverride(null);
    WebBlockServer.notifyPortBusyForTest = null;
    WebBlockServer.isDaemonHealthyForTest = null;
    await WebBlockServer.stop();
  });

  group('PORT-1 WebBlockServer portBusy', () {
    test('1. occupied port does not fall back to random port and sets portBusy = true', () async {
      final blocker = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      addTearDown(() async {
        await blocker.close();
      });
      final targetPort = blocker.port;

      final started = await WebBlockServer.start(
        port: targetPort,
        requireAuth: false,
        retryInterval: const Duration(milliseconds: 50),
      );

      expect(started, isFalse);
      expect(WebBlockServer.isRunning, isFalse);
      expect(WebBlockServer.portBusy, isTrue);
      expect(WebBlockServer.port, targetPort);
    });

    test('2. releasing occupied port recovers within 1 retry cycle on target port', () async {
      final blocker = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      final targetPort = blocker.port;
      var closed = false;
      addTearDown(() async {
        if (!closed) await blocker.close();
      });

      final started = await WebBlockServer.start(
        port: targetPort,
        requireAuth: false,
        retryInterval: const Duration(milliseconds: 60),
      );
      expect(started, isFalse);
      expect(WebBlockServer.portBusy, isTrue);

      await blocker.close();
      closed = true;

      // Wait up to ~200ms (well within 1-2 retry cycles of 60ms)
      for (var i = 0; i < 10; i++) {
        if (WebBlockServer.isRunning && !WebBlockServer.portBusy) break;
        await Future<void>.delayed(const Duration(milliseconds: 25));
      }

      expect(WebBlockServer.isRunning, isTrue);
      expect(WebBlockServer.portBusy, isFalse);
      expect(WebBlockServer.port, targetPort);
    });

    test('4. free port from start behaves normally (regression)', () async {
      final probe = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      final targetPort = probe.port;
      await probe.close();

      final started = await WebBlockServer.start(
        port: targetPort,
        requireAuth: false,
        retryInterval: const Duration(milliseconds: 50),
      );

      expect(started, isTrue);
      expect(WebBlockServer.isRunning, isTrue);
      expect(WebBlockServer.portBusy, isFalse);
      expect(WebBlockServer.port, targetPort);
    });

    test('5. sends 1 notification on desktop when portBusy, 0 on Android', () async {
      final blocker = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      addTearDown(() async {
        await blocker.close();
      });
      final targetPort = blocker.port;

      final notifiedPorts = <int>[];
      WebBlockServer.notifyPortBusyForTest = (p) async => notifiedPorts.add(p);

      await WebBlockServer.start(
        port: targetPort,
        requireAuth: false,
        isAndroidOverride: false,
        retryInterval: const Duration(milliseconds: 40),
      );
      await Future<void>.delayed(const Duration(milliseconds: 110));
      expect(notifiedPorts, [targetPort]);

      await WebBlockServer.stop();
      notifiedPorts.clear();

      await WebBlockServer.start(
        port: targetPort,
        requireAuth: true,
        isAndroidOverride: true,
        retryInterval: const Duration(milliseconds: 40),
      );
      expect(WebBlockServer.portBusy, isTrue);
      expect(notifiedPorts, isEmpty);
    });

    test('6. Linux daemon unhealthy on apiPort sets portBusy and recovers when daemon becomes healthy', () async {
      ServerSocket? blocker;
      try {
        blocker = await ServerSocket.bind(InternetAddress.loopbackIPv4, ChronosProfile.apiPort);
        addTearDown(() async => await blocker?.close());
      } on SocketException {
        // Port already occupied on this host; bind still fails when daemon is unhealthy.
      }

      var daemonHealthy = false;
      WebBlockServer.isDaemonHealthyForTest = (_) async => daemonHealthy;

      final started = await WebBlockServer.start(
        port: ChronosProfile.apiPort,
        requireAuth: false,
        retryInterval: const Duration(milliseconds: 50),
      );

      expect(started, isFalse);
      expect(WebBlockServer.isRunning, isFalse);
      expect(WebBlockServer.portBusy, isTrue);
      expect(WebBlockServer.port, ChronosProfile.apiPort);

      daemonHealthy = true;
      for (var i = 0; i < 10; i++) {
        if (WebBlockServer.isRunning && !WebBlockServer.portBusy) break;
        await Future<void>.delayed(const Duration(milliseconds: 25));
      }

      expect(WebBlockServer.isRunning, isTrue);
      expect(WebBlockServer.portBusy, isFalse);
      expect(WebBlockServer.port, ChronosProfile.apiPort);
    });
  });

  group('PORT-1 HomeScreen portBusy banner', () {
    Widget buildHome() {
      return MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: HomeScreen(
          isDbReady: true,
          onboardingState: const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'SELF_CONTROL',
            deviceRole: 'NONE',
            deviceId: 'fake-device-1',
            pairingCode: '123456',
            isPaired: false,
            pairingPayloadQr: '',
          ),
          onResetOnboarding: () {},
        ),
      );
    }

    testWidgets('3. shows red banner when portBusy is true and hides when false', (tester) async {
      WebBlockServer.setPortBusyForTest(true, port: 5545);
      addTearDown(() => WebBlockServer.setPortBusyForTest(false));

      await tester.pumpWidget(buildHome());
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));

      const expectedText =
          'Port 5545 is in use by another program. Browser blocking is off until it is freed.';
      expect(find.text(expectedText), findsOneWidget);

      WebBlockServer.setPortBusyForTest(false);
      await tester.pump();
      expect(find.text(expectedText), findsNothing);
    });
  });
}
