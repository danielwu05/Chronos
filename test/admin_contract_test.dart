import 'dart:io';

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _wrapDialog(Widget child) {
  final style = chronosStyleCatalog.first;
  return MaterialApp(
    locale: const Locale('pt'),
    theme: style.toThemeData(Brightness.dark),
    home: Scaffold(body: child),
  );
}

void main() {
  setUp(() {
    setAppLanguageCode('pt-BR');
    ChronosGuardService.applyAdminContractOverride = null;
    ChronosGuardService.releaseAdminContractOverride = null;
  });

  group('ChronosGuardService admin contract', () {
    test('applyAdminContract builds expected pkexec command and handles success/cancel', () async {
      final calls = <(String, List<String>)>[];
      final res = await ChronosGuardService.applyAdminContract(
        mode: 'SELF_CONTROL',
        untilUtc: 1800000000,
        userOverride: 'alice',
        guardInstalledOverride: true,
        guardSupportsContractOverride: true,
        processRunner: (exe, args) async {
          calls.add((exe, args));
          return ProcessResult(0, 0, 'ok', '');
        },
      );
      expect(res.success, isTrue);
      expect(calls, hasLength(1));
      expect(calls.first.$1, 'pkexec');
      expect(calls.first.$2, [
        ChronosGuardService.guardBinary,
        'contract-apply',
        'alice',
        'SELF_CONTROL',
        '1800000000',
      ]);

      final cancelled = await ChronosGuardService.applyAdminContract(
        mode: 'PARENTAL',
        userOverride: 'alice',
        guardInstalledOverride: true,
        guardSupportsContractOverride: true,
        processRunner: (_, _) async => ProcessResult(0, 126, '', ''),
      );
      expect(cancelled.success, isFalse);
      expect(cancelled.message, tr.autorizacaoCancelada);
    });

    test('releaseAdminContract builds expected pkexec command and surfaces refusal', () async {
      final calls = <(String, List<String>)>[];
      final ok = await ChronosGuardService.releaseAdminContract(
        authorization: 'anti-cheat',
        userOverride: 'alice',
        guardInstalledOverride: true,
        processRunner: (exe, args) async {
          calls.add((exe, args));
          return ProcessResult(0, 0, 'ok', '');
        },
      );
      expect(ok.success, isTrue);
      expect(calls.first.$1, 'pkexec');
      expect(calls.first.$2, [
        ChronosGuardService.guardBinary,
        'contract-release',
        'alice',
        'anti-cheat',
      ]);

      final denied = await ChronosGuardService.releaseAdminContract(
        authorization: 'none',
        userOverride: 'alice',
        guardInstalledOverride: true,
        processRunner: (_, _) async =>
            ProcessResult(0, 1, '', 'chronos-guard: liberação recusada: autorização ausente.'),
      );
      expect(denied.success, isFalse);
      expect(denied.message, contains('liberação recusada'));
    });

    test('contractStatus parses guard stdout without elevation', () async {
      final calls = <(String, List<String>)>[];
      final st = await ChronosGuardService.contractStatus(
        userOverride: 'alice',
        guardInstalledOverride: true,
        processRunner: (exe, args) async {
          calls.add((exe, args));
          return ProcessResult(
            0,
            0,
            'active=1\nexpired=0\nuser=alice\nmode=SELF_CONTROL\nuntil_utc=2000\nremaining_seconds=320\n',
            '',
          );
        },
      );
      expect(calls.first.$1, ChronosGuardService.guardBinary);
      expect(calls.first.$2, ['contract-status', 'alice']);
      expect(st.active, isTrue);
      expect(st.expired, isFalse);
      expect(st.mode, 'SELF_CONTROL');
      expect(st.untilUtc, 2000);
      expect(st.remainingSeconds, 320);
    });

    test('applyAdminContract upgrades outdated guard script before contract-apply', () async {
      final bundled = File('system/guard/chronos-guard').readAsStringSync();
      expect(ChronosGuardService.guardScriptSupportsCurrentContract(bundled), isTrue);
      expect(
        ChronosGuardService.guardScriptSupportsCurrentContract('cmd_contract_apply() { :; }'),
        isFalse,
      );

      final events = <String>[];
      final res = await ChronosGuardService.applyAdminContract(
        mode: 'SELF_CONTROL',
        untilUtc: 1800000000,
        userOverride: 'alice',
        guardInstalledOverride: true,
        installedGuardScriptOverride: '#!/usr/bin/env bash\ncmd_contract_apply() { :; }\n',
        upgradeGuardOverride: () async {
          events.add('upgrade');
          return const ActionFeedback(success: true, message: 'upgraded');
        },
        processRunner: (exe, args) async {
          events.add('$exe ${args.join(' ')}');
          return ProcessResult(0, 0, 'ok', '');
        },
      );
      expect(res.success, isTrue);
      expect(events, [
        'upgrade',
        'pkexec ${ChronosGuardService.guardBinary} contract-apply alice SELF_CONTROL 1800000000',
      ]);
    });
  });

  group('AntiCheatDialog admin contract flow', () {
    void setLargeScreen(WidgetTester tester) {
      tester.view.physicalSize = const Size(1280, 960);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);
    }

    testWidgets('explains admin contract and asks confirmation before calling guard', (tester) async {
      setLargeScreen(tester);
      var enableCalled = 0;
      String? appliedMode;
      int? appliedUntil;
      bool? appliedGuestBlock;

      await tester.pumpWidget(
        _wrapDialog(
          AntiCheatDialog(
            onStateChanged: () {},
            contractGuardAvailableOverride: true,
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
              enableCalled++;
              return const ActionFeedback(success: true, message: 'ok');
            },
            installExtensionsOverride: ({required isAntiCheatActive}) async {},
            applyGuestModeBlockOverride: (blocked) async {
              appliedGuestBlock = blocked;
              return null;
            },
            applyAdminContractOverride: ({required mode, untilUtc}) async {
              appliedMode = mode;
              appliedUntil = untilUtc;
              return const ActionFeedback(success: true, message: 'ok');
            },
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Tap primary activation button -> opens confirmation dialog first.
      await tester.tap(find.text(tr.ativarAntiCheatRestrito));
      await tester.pumpAndSettle();

      expect(find.text('Contrato de administrador'), findsOneWidget);
      expect(find.textContaining('Ao prosseguir, o sistema pedirá sua senha'), findsOneWidget);
      expect(enableCalled, 0);
      expect(appliedMode, isNull);

      // Confirm -> now enables Anti-Burla and applies contract.
      await tester.tap(find.text(tr.entendiAtivar));
      await tester.pumpAndSettle();

      expect(enableCalled, 1);
      expect(appliedMode, 'SELF_CONTROL');
      expect(appliedUntil, isNull);
      expect(appliedGuestBlock, isTrue);
    });

    testWidgets('unchecking contract checkbox skips pkexec contract application', (tester) async {
      setLargeScreen(tester);
      var enableCalled = 0;
      var applyCalled = 0;

      await tester.pumpWidget(
        _wrapDialog(
          AntiCheatDialog(
            onStateChanged: () {},
            contractGuardAvailableOverride: true,
            getAntiCheatStateOverride: () async => const AntiCheatStateDto(
              isActive: false,
              mode: 'OFF',
              nukeRemainingSeconds: 0,
              challengeText: '',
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
              enableCalled++;
              return const ActionFeedback(success: true, message: 'ok');
            },
            installExtensionsOverride: ({required isAntiCheatActive}) async {},
            applyAdminContractOverride: ({required mode, untilUtc}) async {
              applyCalled++;
              return const ActionFeedback(success: true, message: 'ok');
            },
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.ativarAntiCheatRestrito));
      await tester.pumpAndSettle();

      expect(find.textContaining('autorização do responsável'), findsOneWidget);

      await tester.tap(find.byType(CheckboxListTile));
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.entendiAtivar));
      await tester.pumpAndSettle();

      expect(enableCalled, 1);
      expect(applyCalled, 0);
    });

    testWidgets('cancelling confirmation does not activate Anti-Burla or contract', (tester) async {
      setLargeScreen(tester);
      var enableCalled = 0;
      var applyCalled = 0;

      await tester.pumpWidget(
        _wrapDialog(
          AntiCheatDialog(
            onStateChanged: () {},
            contractGuardAvailableOverride: true,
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
              enableCalled++;
              return const ActionFeedback(success: true, message: 'ok');
            },
            applyAdminContractOverride: ({required mode, untilUtc}) async {
              applyCalled++;
              return const ActionFeedback(success: true, message: 'ok');
            },
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.ativarAntiCheatRestrito));
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.cancelar));
      await tester.pumpAndSettle();

      expect(enableCalled, 0);
      expect(applyCalled, 0);
    });

    testWidgets('completing challenge releases SELF_CONTROL admin contract', (tester) async {
      setLargeScreen(tester);
      String? releasedAuth;
      var active = true;

      await tester.pumpWidget(
        MaterialApp(
          locale: const Locale('pt'),
          theme: chronosStyleCatalog.first.toThemeData(Brightness.dark),
          home: Builder(
            builder: (context) => Scaffold(
              body: ElevatedButton(
                onPressed: () => showDialog<bool>(
                  context: context,
                  builder: (_) => AntiCheatDialog(
                    onStateChanged: () {},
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
                    releaseAdminContractOverride: ({required authorization}) async {
                      releasedAuth = authorization;
                      return const ActionFeedback(success: true, message: 'ok');
                    },
                  ),
                ),
                child: const Text('open'),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();

      await tester.enterText(find.byType(TextField), 'ab');
      await tester.pumpAndSettle();

      await tester.tap(find.text(tr.destravarAntiCheat));
      await tester.pumpAndSettle();

      expect(releasedAuth, 'anti-cheat');
    });
  });
}
