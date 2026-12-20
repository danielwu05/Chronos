import 'dart:async';
import 'dart:io';

import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('isDoNotDisturbOn uses injected processRunner for all supported backends', () async {
    final called = <String>[];
    final offServices = LinuxPlatformServices(
      processRunner: (exe, args) async {
        called.add(exe);
        return ProcessResult(0, 1, '', '');
      },
    );
    expect(await offServices.isDoNotDisturbOn(), isFalse);
    expect(called, ['omarchy-shell', 'makoctl', 'dunstctl', 'swaync-client', 'gsettings']);

    final gsettingsDnd = LinuxPlatformServices(
      processRunner: (exe, args) async {
        if (exe == 'gsettings') {
          return ProcessResult(0, 0, 'false\n', '');
        }
        return ProcessResult(0, 1, '', '');
      },
    );
    expect(await gsettingsDnd.isDoNotDisturbOn(), isTrue);

    final omarchyDnd = LinuxPlatformServices(
      processRunner: (exe, args) async {
        if (exe == 'omarchy-shell') {
          return ProcessResult(0, 0, 'on\n', '');
        }
        return ProcessResult(0, 1, '', '');
      },
    );
    expect(await omarchyDnd.isDoNotDisturbOn(), isTrue);
  });

  testWidgets('isDoNotDisturbOn returns false in <= ~2s per program when processRunner hangs', (tester) async {
    final calls = <String>[];
    final services = LinuxPlatformServices(
      processRunner: (exe, args) {
        calls.add(exe);
        return Completer<ProcessResult>().future;
      },
    );

    bool? result;
    unawaited(services.isDoNotDisturbOn().then((v) => result = v));
    for (var i = 0; i < 5; i++) {
      await tester.pump(const Duration(seconds: 2));
    }
    await tester.pump();

    expect(calls, ['omarchy-shell', 'makoctl', 'dunstctl', 'swaync-client', 'gsettings']);
    expect(result, isFalse);
  });
}
