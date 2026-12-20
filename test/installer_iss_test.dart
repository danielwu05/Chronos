import 'dart:io';
import 'package:flutter_test/flutter_test.dart';

void main() {
  final issFile = File('windows/installer/chronos.iss');
  late String issContent;

  setUpAll(() {
    expect(
      issFile.existsSync(),
      isTrue,
      reason: 'windows/installer/chronos.iss must exist',
    );
    issContent = issFile.readAsStringSync();
  });

  String extractBlock(String startMarker, String endMarker) {
    final startIdx = issContent.indexOf(startMarker);
    expect(
      startIdx,
      isNot(-1),
      reason: 'Expected to find "$startMarker" in chronos.iss',
    );
    final endIdx = issContent.indexOf(endMarker, startIdx + startMarker.length);
    expect(
      endIdx,
      isNot(-1),
      reason: 'Expected to find "$endMarker" after "$startMarker"',
    );
    return issContent.substring(startIdx, endIdx + endMarker.length);
  }

  test(
    '1. PrepareToInstall terminates chronos_app.exe AFTER StopGuardServiceAndWait',
    () {
      final block = extractBlock(
        'function PrepareToInstall(var NeedsRestart: Boolean): String;',
        'procedure CurStepChanged(CurStep: TSetupStep);',
      );
      final stopIdx = block.indexOf('StopGuardServiceAndWait');
      expect(stopIdx, isNot(-1));

      final hasAppExe =
          block.contains('{#MyAppExeName}') ||
          block.contains('chronos_app.exe');
      expect(
        hasAppExe,
        isTrue,
        reason: 'PrepareToInstall must terminate {#MyAppExeName}',
      );

      final appKillIdx = block.contains('{#MyAppExeName}')
          ? block.indexOf('{#MyAppExeName}')
          : block.indexOf('chronos_app.exe');
      expect(
        appKillIdx,
        greaterThan(stopIdx),
        reason:
            'chronos_app.exe termination must happen AFTER StopGuardServiceAndWait',
      );
    },
  );

  test(
    '2. DeinitializeSetup restarts guard service (sc start) when install did not finish',
    () {
      expect(
        issContent.contains('procedure DeinitializeSetup'),
        isTrue,
        reason: 'chronos.iss must define DeinitializeSetup',
      );
      final startIdx = issContent.indexOf('procedure DeinitializeSetup');
      final block = issContent.substring(startIdx);
      final hasScStart =
          RegExp(r"sc(\.exe)?['\s,]+start", caseSensitive: false).hasMatch(block);
      expect(
        hasScStart,
        isTrue,
        reason: 'DeinitializeSetup must restart guard service via sc start',
      );
    },
  );

  test('3. ssPostInstall continues calling WriteGuardConfAndRegisterService', () {
    final block = extractBlock(
      'procedure CurStepChanged(CurStep: TSetupStep);',
      'function IsAntiCheatActiveInStatusJson',
    );
    expect(block.contains('ssPostInstall'), isTrue);
    expect(block.contains('WriteGuardConfAndRegisterService'), isTrue);
  });

  test('4. Anti-Cheat uninstall check remains present', () {
    expect(issContent.contains('function InitializeUninstall(): Boolean;'), isTrue);
    expect(issContent.contains('IsAntiCheatActiveInStatusJson'), isTrue);
    expect(issContent.contains('IsUninstallExplicitlyInactive'), isTrue);
    expect(issContent.contains('--check-uninstall'), isTrue);
  });

  test('5. Installer registers and removes SafeBoot Minimal and Network keys for chronos-guard', () {
    final minimalSubkey = r'SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\{#MyGuardServiceName}';
    final networkSubkey = r'SYSTEM\CurrentControlSet\Control\SafeBoot\Network\{#MyGuardServiceName}';
    final minimalLiteral = r'SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\chronos-guard';
    final networkLiteral = r'SYSTEM\CurrentControlSet\Control\SafeBoot\Network\chronos-guard';

    final hasMinimal = issContent.contains(minimalSubkey) || issContent.contains(minimalLiteral);
    final hasNetwork = issContent.contains(networkSubkey) || issContent.contains(networkLiteral);
    expect(hasMinimal, isTrue, reason: 'chronos.iss must configure SafeBoot\\Minimal key for chronos-guard');
    expect(hasNetwork, isTrue, reason: 'chronos.iss must configure SafeBoot\\Network key for chronos-guard');

    // Must set default value to "Service" and remove on uninstall (uninsdeletekey and/or apply_safeboot --remove)
    expect(
      issContent.contains('ValueData: "Service"') || issContent.contains('apply_safeboot'),
      isTrue,
      reason: 'chronos.iss must set SafeBoot default value to Service',
    );
    final uninstallBlock = issContent.substring(issContent.indexOf('procedure CurUninstallStepChanged'));
    final removesOnUninstall =
        (issContent.contains('SafeBoot\\Minimal\\') && issContent.contains('uninsdeletekey')) &&
        (issContent.contains('SafeBoot\\Network\\') && issContent.contains('uninsdeletekey')) ||
        uninstallBlock.contains('apply_safeboot --remove');
    expect(
      removesOnUninstall,
      isTrue,
      reason: 'chronos.iss must remove SafeBoot keys on uninstall',
    );
  });
}
