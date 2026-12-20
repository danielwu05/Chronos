import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/services/extension_packager.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('UNINSTALL-HOME-L 2c: PAC sem DIRECT com AB + política Chromium', () {
    late Directory root;
    late String store;
    late File pacFile;
    late File snapPacFile;
    late File chromePolicy;
    late File dbFile;
    late File vaultStateFile;

    setUp(() {
      root = Directory.systemTemp.createTempSync('chronos_2c_guard_test_');
      store = '${root.path}/usr/local/share/chronos';
      Directory(store).createSync(recursive: true);
      File('$store/chronos.crx').writeAsBytesSync([0x43, 0x72, 0x32, 0x34]);
      File('$store/guard.conf').writeAsStringSync(
        'EXTENSION_ID="jmbcpjljbgjabggbblfajojeahficjgi"\n'
        'FIREFOX_ADDON_ID="chronos-focus@chronos.local"\n'
        'VERSION="1.3.0"\n'
        'BLOCK_INCOGNITO=0\n'
        'BLOCK_GUEST=1\n'
        'TARGET_USER="tester"\n'
        'DB_PATH="/home/tester/Documents/chronos.db"\n',
      );
      Directory('${root.path}/etc/chromium/policies/managed').createSync(recursive: true);
      Directory('${root.path}/etc/firefox/policies').createSync(recursive: true);
      Directory('${root.path}/snap/firefox').createSync(recursive: true);
      Directory('${root.path}/home/tester/Documents').createSync(recursive: true);
      Directory('${root.path}/var/lib/chronos/vault/tester').createSync(recursive: true);

      pacFile = File('$store/proxy.pac');
      snapPacFile = File('${root.path}/etc/firefox/policies/chronos-proxy.pac');
      chromePolicy = File('${root.path}/etc/chromium/policies/managed/chronos-focus.json');
      dbFile = File('${root.path}/home/tester/Documents/chronos.db');
      vaultStateFile = File('${root.path}/var/lib/chronos/vault/tester/state.json');
    });

    tearDown(() {
      if (root.existsSync()) root.deleteSync(recursive: true);
    });

    void writeDbAntiCheat(String mode, {int nukeUntil = 0}) {
      if (dbFile.existsSync()) dbFile.deleteSync();
      final py = Process.runSync('python3', [
        '-c',
        'import sqlite3, sys; c=sqlite3.connect(sys.argv[1]); '
            'c.execute("CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL)"); '
            'c.execute("INSERT INTO app_config VALUES (\'anti_cheat_mode\', ?, 0)", (sys.argv[2],)); '
            'c.execute("INSERT INTO app_config VALUES (\'anti_cheat_nuke_until_utc\', ?, 0)", (sys.argv[3],)); '
            'c.commit(); c.close()',
        dbFile.path,
        mode,
        '$nukeUntil',
      ]);
      expect(py.exitCode, 0, reason: '${py.stderr}');
    }

    void writeVaultAntiCheat(String mode, {int nukeUntil = 0}) {
      vaultStateFile.writeAsStringSync(jsonEncode({
        'snapshot': {
          'config': {
            'anti_cheat_mode': mode,
            'anti_cheat_nuke_until_utc': '$nukeUntil',
          },
        },
      }));
    }

    ProcessResult runGuard(List<String> args, {Map<String, String>? extraEnv}) {
      return Process.runSync(
        'bash',
        ['system/guard/chronos-guard', ...args],
        environment: {
          'CHRONOS_GUARD_ROOT': root.path,
          ...?extraEnv,
        },
      );
    }

    test('2c: AB on/off toggles ; DIRECT in PAC and switches Chromium policy away from http://127.0.0.1:4545/proxy.pac', () {
      // 1. AB OFF -> fail-open PAC (; DIRECT) and Chromium pac_script as before.
      writeDbAntiCheat('OFF');
      var res = runGuard(['apply']);
      expect(res.exitCode, 0, reason: '${res.stderr}');

      var pac = pacFile.readAsStringSync();
      expect(pac, contains('PROXY 127.0.0.1:4546; DIRECT'));
      expect(pac, contains('shExpMatch(host, "127.*")'));
      expect(pac, contains('host === "localhost"'));
      expect(pac, contains('return "DIRECT";'));
      expect(snapPacFile.readAsStringSync(), pac);

      var cr = jsonDecode(chromePolicy.readAsStringSync()) as Map<String, dynamic>;
      var proxy = cr['ProxySettings'] as Map<String, dynamic>;
      expect(proxy['ProxyMode'], 'pac_script');
      expect(proxy['ProxyPacUrl'], 'http://127.0.0.1:4545/proxy.pac');

      // 2. AB ON (CHALLENGE) -> PAC without ; DIRECT, localhost/127.* still DIRECT,
      // and Chromium uses fixed_servers (does not depend on 4545/proxy.pac).
      writeDbAntiCheat('CHALLENGE');
      res = runGuard(['apply']);
      expect(res.exitCode, 0, reason: '${res.stderr}');

      pac = pacFile.readAsStringSync();
      expect(pac, contains('return "PROXY 127.0.0.1:4546";'));
      expect(pac, isNot(contains('; DIRECT')));
      expect(pac, contains('shExpMatch(host, "127.*")'));
      expect(pac, contains('host === "localhost"'));
      expect(pac, contains('host === "::1"'));
      expect(pac, contains('return "DIRECT";'));
      expect(snapPacFile.readAsStringSync(), pac);

      cr = jsonDecode(chromePolicy.readAsStringSync()) as Map<String, dynamic>;
      proxy = cr['ProxySettings'] as Map<String, dynamic>;
      expect(proxy['ProxyMode'], 'fixed_servers');
      expect(proxy['ProxyServer'], '127.0.0.1:4546');
      expect(proxy.containsKey('ProxyPacUrl'), isFalse);
      final bypass = proxy['ProxyBypassList'] as String;
      expect(bypass, contains('localhost'));
      expect(bypass, contains('127.0.0.1'));
      expect(bypass, contains('[::1]'));

      // 3. Vault CHALLENGE wins even if DB was tampered to OFF.
      writeDbAntiCheat('OFF');
      writeVaultAntiCheat('CHALLENGE');
      res = runGuard(['apply']);
      expect(res.exitCode, 0, reason: '${res.stderr}');
      pac = pacFile.readAsStringSync();
      expect(pac, contains('return "PROXY 127.0.0.1:4546";'));
      expect(pac, isNot(contains('; DIRECT')));

      // 4. AB turned OFF in vault -> PAC rewritten back with ; DIRECT and Chromium back to pac_script.
      writeVaultAntiCheat('OFF');
      res = runGuard(['apply']);
      expect(res.exitCode, 0, reason: '${res.stderr}');

      pac = pacFile.readAsStringSync();
      expect(pac, contains('PROXY 127.0.0.1:4546; DIRECT'));
      expect(snapPacFile.readAsStringSync(), pac);
      cr = jsonDecode(chromePolicy.readAsStringSync()) as Map<String, dynamic>;
      proxy = cr['ProxySettings'] as Map<String, dynamic>;
      expect(proxy['ProxyMode'], 'pac_script');
      expect(proxy['ProxyPacUrl'], 'http://127.0.0.1:4545/proxy.pac');

      // 5. BLOCK_INCOGNITO=1 with AB=1 keeps IncognitoModeAvailability: 1 (no ProxySettings).
      writeVaultAntiCheat('CHALLENGE');
      res = runGuard(['set-incognito', '1']);
      expect(res.exitCode, 0, reason: '${res.stderr}');
      cr = jsonDecode(chromePolicy.readAsStringSync()) as Map<String, dynamic>;
      expect(cr['IncognitoModeAvailability'], 1);
      expect(cr.containsKey('ProxySettings'), isFalse);
      expect(pacFile.readAsStringSync(), contains('return "PROXY 127.0.0.1:4546";'));
      expect(pacFile.readAsStringSync(), isNot(contains('; DIRECT')));
    });

    test('2c: WebBlockServer.buildProxyPacContent and ExtensionPackager.ensureProxyCaAndPac toggle ; DIRECT with AB', () async {
      final pacOff = WebBlockServer.buildProxyPacContent(proxyPort: 4546, antiCheatActive: false);
      expect(pacOff, contains('return "PROXY 127.0.0.1:4546; DIRECT";'));
      expect(pacOff, contains('host === "localhost"'));
      expect(pacOff, contains('shExpMatch(host, "127.*")'));
      expect(pacOff, contains('return "DIRECT";'));

      final pacOn = WebBlockServer.buildProxyPacContent(proxyPort: 4546, antiCheatActive: true);
      expect(pacOn, contains('return "PROXY 127.0.0.1:4546";'));
      expect(pacOn, isNot(contains('; DIRECT')));
      expect(pacOn, contains('host === "localhost"'));
      expect(pacOn, contains('shExpMatch(host, "127.*")'));
      expect(pacOn, contains('host === "::1"'));
      expect(pacOn, contains('return "DIRECT";'));

      final tmpHome = Directory.systemTemp.createTempSync('chronos_2c_home_');
      addTearDown(() => tmpHome.deleteSync(recursive: true));

      final caDir = Directory('${tmpHome.path}/.local/share/chronos/ca')..createSync(recursive: true);
      File('${caDir.path}/chronos-proxy-ca.crt').writeAsStringSync('-----BEGIN CERTIFICATE-----\nFAKE\n-----END CERTIFICATE-----\n');
      File('${caDir.path}/chronos-proxy-ca.key').writeAsStringSync('FAKEKEY');

      final calls = <(String, List<String>)>[];
      await ChronosGuardService.syncPacAndPoliciesOnAntiCheatChange(
        antiCheatActive: true,
        homeOverride: tmpHome.path,
        guardInstalledOverride: true,
        isDevOverride: false,
        processRunner: (exe, args) async {
          calls.add((exe, args));
          return ProcessResult(0, 0, '', '');
        },
      );
      expect(
        File('${tmpHome.path}/.local/share/chronos/proxy.pac').readAsStringSync(),
        contains('return "PROXY 127.0.0.1:4546";'),
      );
      expect(
        File('${tmpHome.path}/.local/share/chronos/proxy.pac').readAsStringSync(),
        isNot(contains('; DIRECT')),
      );
      expect(
        File('${tmpHome.path}/.local/share/chronos/ca/proxy.pac').readAsStringSync(),
        isNot(contains('; DIRECT')),
      );
      expect(calls, isEmpty, reason: 'AB change must NOT invoke pkexec (watch applies policies within 5s)');

      await ChronosGuardService.syncPacAndPoliciesOnAntiCheatChange(
        antiCheatActive: false,
        homeOverride: tmpHome.path,
        guardInstalledOverride: true,
        isDevOverride: false,
        processRunner: (exe, args) async {
          calls.add((exe, args));
          return ProcessResult(0, 0, '', '');
        },
      );
      expect(
        File('${tmpHome.path}/.local/share/chronos/proxy.pac').readAsStringSync(),
        contains('return "PROXY 127.0.0.1:4546; DIRECT";'),
      );
      expect(calls, isEmpty, reason: 'AB disable must NOT invoke pkexec');

      await ExtensionPackager.ensureProxyCaAndPac(
        homeDirOverride: tmpHome.path,
        antiCheatActiveOverride: false,
      );
      expect(
        File('${tmpHome.path}/.local/share/chronos/proxy.pac').readAsStringSync(),
        contains('return "PROXY 127.0.0.1:4546; DIRECT";'),
      );
    });
  });
}
