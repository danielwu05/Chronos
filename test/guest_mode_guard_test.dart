import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

class _StagingFakeApi extends FakeRustLibApi {
  bool priv = true;
  bool guest = false;

  @override
  bool crateApiAdultGetPrivateBrowsingBlock() => priv;

  @override
  bool crateApiAdultGetGuestModeBlock() => guest;
}

void main() {
  group('chronos-guard guest mode and incognito policies (CHRONOS_GUARD_ROOT)', () {
    late Directory root;
    late String store;
    late File chromePolicy;
    late File firefoxPolicy;

    setUp(() {
      root = Directory.systemTemp.createTempSync('chronos_guard_guest_test_');
      store = '${root.path}/usr/local/share/chronos';
      Directory(store).createSync(recursive: true);
      // Dummy CRX and XPI so cmd_apply runs without real assets.
      File('$store/chronos.crx').writeAsBytesSync([0x43, 0x72, 0x32, 0x34]);
      File('$store/guard.conf').writeAsStringSync(
        'EXTENSION_ID="jmbcpjljbgjabggbblfajojeahficjgi"\n'
        'FIREFOX_ADDON_ID="chronos-focus@chronos.local"\n'
        'VERSION="1.1.0"\n'
        'BLOCK_INCOGNITO=1\n'
        'BLOCK_GUEST=1\n',
      );
      // Fake browser directories inside CHRONOS_GUARD_ROOT.
      Directory('${root.path}/etc/chromium/policies/managed').createSync(recursive: true);
      Directory('${root.path}/etc/firefox/policies').createSync(recursive: true);
      chromePolicy = File('${root.path}/etc/chromium/policies/managed/chronos-focus.json');
      firefoxPolicy = File('${root.path}/etc/firefox/policies/policies.json');
    });

    tearDown(() {
      if (root.existsSync()) root.deleteSync(recursive: true);
    });

    ProcessResult runGuard(List<String> args) => Process.runSync(
          'bash',
          ['system/guard/chronos-guard', ...args],
          environment: {'CHRONOS_GUARD_ROOT': root.path},
        );

    Map<String, dynamic> readJson(File f) =>
        jsonDecode(f.readAsStringSync()) as Map<String, dynamic>;

    test('all 4 combinations of incognito (on/off) x guest (on/off) emit exact Chromium & Firefox policies', () {
      // 1. incognito=1, guest=1 (default)
      var res = runGuard(['apply']);
      expect(res.exitCode, 0, reason: '${res.stderr}');
      var cr = readJson(chromePolicy);
      var ff = (readJson(firefoxPolicy)['policies'] as Map<String, dynamic>);
      expect(cr['IncognitoModeAvailability'], 1);
      expect(cr.containsKey('ProxySettings'), isFalse);
      expect(cr['BrowserGuestModeEnabled'], isFalse);
      expect(cr['BrowserAddPersonEnabled'], isFalse);
      expect(ff['DisablePrivateBrowsing'], isTrue);
      final ffBaseline = firefoxPolicy.readAsStringSync();

      // 2. incognito=1, guest=0 (set-guest 0 does not alter BLOCK_INCOGNITO or Firefox policy)
      res = runGuard(['set-guest', '0']);
      expect(res.exitCode, 0, reason: '${res.stderr}');
      expect(File('$store/guest.conf').readAsStringSync().trim(), 'BLOCK_GUEST=0');
      expect(File('$store/private.conf').existsSync(), isFalse);
      cr = readJson(chromePolicy);
      expect(cr['IncognitoModeAvailability'], 1);
      expect(cr.containsKey('ProxySettings'), isFalse);
      expect(cr.containsKey('BrowserGuestModeEnabled'), isFalse);
      expect(cr.containsKey('BrowserAddPersonEnabled'), isFalse);
      expect(firefoxPolicy.readAsStringSync(), ffBaseline,
          reason: 'Firefox has no guest mode and must remain unchanged');

      // 3. incognito=0, guest=0 (set-incognito 0 does not alter BLOCK_GUEST)
      res = runGuard(['set-incognito', '0']);
      expect(res.exitCode, 0, reason: '${res.stderr}');
      expect(File('$store/private.conf').readAsStringSync().trim(), 'BLOCK_PRIVATE=0');
      expect(File('$store/guest.conf').readAsStringSync().trim(), 'BLOCK_GUEST=0');
      cr = readJson(chromePolicy);
      ff = (readJson(firefoxPolicy)['policies'] as Map<String, dynamic>);
      expect(cr.containsKey('IncognitoModeAvailability'), isFalse);
      expect((cr['ProxySettings'] as Map)['ProxyPacUrl'], 'http://127.0.0.1:4545/proxy.pac');
      expect(cr.containsKey('BrowserGuestModeEnabled'), isFalse);
      expect(cr.containsKey('BrowserAddPersonEnabled'), isFalse);
      expect(ff.containsKey('DisablePrivateBrowsing'), isFalse);
      final ffIncognitoOff = firefoxPolicy.readAsStringSync();

      // 4. incognito=0, guest=1 (set-guest 1 re-enables guest & add-person blocks without touching incognito/Firefox)
      res = runGuard(['set-guest', '1']);
      expect(res.exitCode, 0, reason: '${res.stderr}');
      expect(File('$store/guest.conf').readAsStringSync().trim(), 'BLOCK_GUEST=1');
      expect(File('$store/private.conf').readAsStringSync().trim(), 'BLOCK_PRIVATE=0');
      cr = readJson(chromePolicy);
      expect(cr.containsKey('IncognitoModeAvailability'), isFalse);
      expect((cr['ProxySettings'] as Map)['ProxyPacUrl'], 'http://127.0.0.1:4545/proxy.pac');
      expect(cr['BrowserGuestModeEnabled'], isFalse);
      expect(cr['BrowserAddPersonEnabled'], isFalse);
      expect(firefoxPolicy.readAsStringSync(), ffIncognitoOff,
          reason: 'Firefox policy must not change when toggling guest mode');
    });

    test('migration: existing private.conf=1 keeps guest mode blocked by default', () {
      File('$store/private.conf').writeAsStringSync('BLOCK_PRIVATE=1\n');
      final res = runGuard(['apply']);
      expect(res.exitCode, 0, reason: '${res.stderr}');
      final cr = readJson(chromePolicy);
      expect(cr['IncognitoModeAvailability'], 1);
      expect(cr['BrowserGuestModeEnabled'], isFalse);
      expect(cr['BrowserAddPersonEnabled'], isFalse);
    });

    test('set-guest 0 is refused when anti-cheat is active in fake root db', () {
      final dbDir = Directory('${root.path}/home/tester/Documents')..createSync(recursive: true);
      final dbPath = '${dbDir.path}/chronos.db';
      final py = Process.runSync('python3', [
        '-c',
        'import sqlite3, sys; c=sqlite3.connect(sys.argv[1]); '
            'c.execute("CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL)"); '
            'c.execute("INSERT INTO app_config VALUES (\'anti_cheat_mode\', \'CHALLENGE\', 0)"); '
            'c.commit(); c.close()',
        dbPath,
      ]);
      expect(py.exitCode, 0, reason: '${py.stderr}');

      final denied = runGuard(['set-guest', '0']);
      expect(denied.exitCode, isNot(0));
      expect(File('$store/guest.conf').existsSync(), isFalse);
    });
  });

  test('ChronosGuardService.prepareStaging writes BLOCK_INCOGNITO and BLOCK_GUEST independently', () async {
    final fake = _StagingFakeApi();
    RustLib.initMock(api: fake);

    final tmpHome = Directory.systemTemp.createTempSync('chronos_stage_guest_');
    final tmpStaging = Directory.systemTemp.createTempSync('chronos_stage_out_');
    addTearDown(() {
      if (tmpHome.existsSync()) tmpHome.deleteSync(recursive: true);
      if (tmpStaging.existsSync()) tmpStaging.deleteSync(recursive: true);
    });

    fake.priv = true;
    fake.guest = false;
    await ChronosGuardService.prepareStaging(
      stagingDirOverride: tmpStaging.path,
      homeOverride: tmpHome.path,
    );
    var conf = File('${tmpStaging.path}/guard.conf').readAsStringSync();
    expect(conf, contains('BLOCK_INCOGNITO=1'));
    expect(conf, contains('BLOCK_GUEST=0'));

    fake.priv = false;
    fake.guest = true;
    await ChronosGuardService.prepareStaging(
      stagingDirOverride: tmpStaging.path,
      homeOverride: tmpHome.path,
    );
    conf = File('${tmpStaging.path}/guard.conf').readAsStringSync();
    expect(conf, contains('BLOCK_INCOGNITO=0'));
    expect(conf, contains('BLOCK_GUEST=1'));
  });
}
