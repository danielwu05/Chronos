import 'package:chronos_app/services/self_guard.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('SelfGuard exact Chronos binary matching (SELF-PREFIX)', () {
    test('protects real Chronos binaries with and without .exe', () {
      const own = [
        'chronos',
        'chronos_app',
        'CHRONOS_APP.EXE',
        'chronos_proxy',
        'chronos_vault',
        'chronos_guard_win.exe',
        'chronos-guard',
        'chronos-launcher-env',
        'Chronos-Setup-1.3.0.exe',
        r'C:\Program Files\Chronos\unins000.exe',
        'io.github.danielwu05.chronos',
        'io.github.danielwu05.chronos.dev',
        'com.example.chronos_app',
        'com.example.chronos_app.dev',
      ];
      for (final item in own) {
        expect(
          SelfGuard.isChronosAppTarget(item),
          isTrue,
          reason: '$item must be protected as Chronos',
        );
      }
    });

    test('allows blocking generic chronos-*/chronos_* names and wrong-folder unins000', () {
      const blockable = [
        'chronos-quest',
        'chronos_game.exe',
        'chronos-tracker',
        'Chronos_Notes.exe',
        'chronos-beta',
        'chronos-launcher-steam',
        'chronos-setup-quest.exe',
        'unins000.exe',
        r'C:\Games\MyGame\unins000.exe',
        'chronostimer',
      ];
      for (final item in blockable) {
        expect(
          SelfGuard.isChronosAppTarget(item),
          isFalse,
          reason: '$item is not Chronos and must remain blockable',
        );
      }
    });
  });
}
