import 'dart:io';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('GUARD-SIGTERM-L: cmd_watch exits promptly on SIGTERM/SIGINT', () {
    late Directory tmpDir;

    setUp(() {
      tmpDir = Directory.systemTemp.createTempSync('guard_sigterm_test_');
      Directory('${tmpDir.path}/run/chronos').createSync(recursive: true);
    });

    tearDown(() {
      if (tmpDir.existsSync()) {
        tmpDir.deleteSync(recursive: true);
      }
    });

    Future<void> testSignal(ProcessSignal signal) async {
      // Spawn a dummy sleep process to act as the vault server
      final dummyVault = await Process.start('sleep', ['60']);
      final pidFile = File('${tmpDir.path}/run/chronos/vault-serve.pid');
      pidFile.writeAsStringSync('${dummyVault.pid}\n');

      final proc = await Process.start(
        'bash',
        ['system/guard/chronos-guard', 'watch'],
        environment: {
          ...Platform.environment,
          'CHRONOS_GUARD_ROOT': tmpDir.path,
        },
      );

      // Give cmd_watch a moment to enter the loop and hit sleep 5
      await Future<void>.delayed(const Duration(milliseconds: 500));

      final sw = Stopwatch()..start();
      proc.kill(signal);

      final exitCode = await proc.exitCode.timeout(
        const Duration(seconds: 6),
        onTimeout: () {
          proc.kill(ProcessSignal.sigkill);
          return -999;
        },
      );
      sw.stop();

      // Clean up dummyVault if still alive
      dummyVault.kill(ProcessSignal.sigkill);

      expect(exitCode, 0, reason: 'cmd_watch must exit 0 on $signal (elapsed: ${sw.elapsedMilliseconds}ms)');
      expect(sw.elapsedMilliseconds, lessThan(6000));
      expect(pidFile.existsSync(), isFalse, reason: 'stop_vault_server must remove pid file on $signal');
    }

    test('SIGTERM stops vault server and exits 0 in <= 6s', () async {
      await testSignal(ProcessSignal.sigterm);
    });

    test('SIGINT stops vault server and exits 0 in <= 6s', () async {
      await testSignal(ProcessSignal.sigint);
    });

    test('without signal, cmd_watch keeps running', () async {
      final proc = await Process.start(
        'bash',
        ['system/guard/chronos-guard', 'watch'],
        environment: {
          ...Platform.environment,
          'CHRONOS_GUARD_ROOT': tmpDir.path,
        },
      );

      await Future<void>.delayed(const Duration(seconds: 2));
      // Check if still running by sending sigterm and expecting it wasn't already exited
      final exitedEarly = await proc.exitCode
          .then((_) => true)
          .timeout(const Duration(milliseconds: 100), onTimeout: () => false);
      expect(exitedEarly, isFalse, reason: 'cmd_watch should keep running without signal');

      proc.kill(ProcessSignal.sigkill);
      await proc.exitCode;
    });
  });
}
