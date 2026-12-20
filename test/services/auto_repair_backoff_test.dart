// F-6 W / W-BREATH-NOEXT (15/12): no W o reparo automático da extensão falha sempre (Edge/Chrome sem loja) e,
// a cada ~15 s, renovava a folga do instalador (60 s) → o respiro sem extensão nunca era cobrado.
import 'dart:io';

import 'package:chronos_app/services/browser_extension_guard.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/extension_packager.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  final t0 = DateTime(2026, 12, 15, 22, 0, 0);

  group('shouldAttemptAutoRepair', () {
    test('ar_1 precisa de reparo e nunca travou → tenta', () {
      expect(BrowserExtensionInstaller.shouldAttemptAutoRepair(needsRepair: true, stuckUntil: null, now: t0), isTrue);
    });
    test('ar_2 não precisa de reparo → não tenta', () {
      expect(BrowserExtensionInstaller.shouldAttemptAutoRepair(needsRepair: false, stuckUntil: null, now: t0), isFalse);
    });
    test('ar_3 reparo anterior não resolveu → espera o intervalo', () {
      final until = t0.add(kAutoRepairBackoff);
      expect(BrowserExtensionInstaller.shouldAttemptAutoRepair(needsRepair: true, stuckUntil: until, now: t0.add(const Duration(seconds: 15))), isFalse);
      expect(BrowserExtensionInstaller.shouldAttemptAutoRepair(needsRepair: true, stuckUntil: until, now: until), isTrue);
    });
    test('ar_4 relógio voltou para muito antes do intervalo → tenta (não trava para sempre)', () {
      final until = t0.add(kAutoRepairBackoff);
      expect(
        BrowserExtensionInstaller.shouldAttemptAutoRepair(
            needsRepair: true, stuckUntil: until, now: t0.subtract(const Duration(hours: 1))),
        isTrue,
      );
    });
  });

  group('verifyAndAutoRepairExtensions com intervalo', () {
    late Directory home;
    setUp(() async {
      BrowserExtensionGuard.resetForTest();
      BrowserExtensionInstaller.debugSetRepairStuckUntil(null);
      home = await Directory.systemTemp.createTemp('chronos_ar_');
      final testPem = File('${home.path}/test_fixed.pem');
      final gen = await Process.run('openssl', [
        'genpkey',
        '-algorithm',
        'RSA',
        '-pkeyopt',
        'rsa_keygen_bits:2048',
        '-out',
        testPem.path,
      ]);
      expect(gen.exitCode, equals(0), reason: '${gen.stderr}');
      ExtensionPackager.debugSetTestFixedKeyFromPem(testPem.path);
      await Directory('${home.path}/.config/chromium/Default').create(recursive: true);
    });
    tearDown(() async {
      ExtensionPackager.debugResetTestFixedKey();
      BrowserExtensionInstaller.debugSetRepairStuckUntil(null);
      await home.delete(recursive: true);
    });

    test('ar_5 travado: não repara e NÃO renova a folga do instalador', () async {
      BrowserExtensionInstaller.debugSetRepairStuckUntil(DateTime.now().add(kAutoRepairBackoff));
      await BrowserExtensionInstaller.verifyAndAutoRepairExtensions(
        hasActiveSiteRules: true,
        isAntiCheatActive: true,
        homeOverride: home.path,
      );
      expect(BrowserExtensionGuard.lastInstallAt, isNull);
      final extJson = File('${home.path}/.config/chromium/External Extensions/${BrowserExtensionInstaller.extensionId}.json');
      expect(extJson.existsSync(), isFalse);
    });

    test('ar_6 intervalo vencido: repara, marca a folga e, como ficou pronto, limpa a trava', () async {
      BrowserExtensionInstaller.debugSetRepairStuckUntil(DateTime.now().subtract(const Duration(seconds: 1)));
      await BrowserExtensionInstaller.verifyAndAutoRepairExtensions(
        hasActiveSiteRules: true,
        isAntiCheatActive: true,
        homeOverride: home.path,
      );
      expect(BrowserExtensionGuard.lastInstallAt, isNotNull);
      final extJson = File('${home.path}/.config/chromium/External Extensions/${BrowserExtensionInstaller.extensionId}.json');
      expect(extJson.existsSync(), isTrue);
      expect(BrowserExtensionInstaller.debugRepairStuckUntil, isNull);
    });
  });
}
