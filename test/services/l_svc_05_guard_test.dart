import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

void main() {
  group('L-SVC-05: chronos-guard watch enforces user systemd units and autostart (CHRONOS_GUARD_ROOT)', () {
    late Directory root;
    late String store;
    late String home;
    late String systemdUserDir;
    late String runtimeSystemdDir;
    late String autostartDir;
    late File vaultStateFile;
    late File tamperLogFile;
    late File systemctlLogFile;
    late File privdropLogFile;

    const validProxyUnit = '''[Unit]
Description=Chronos Focus Filtering Proxy & Local API Daemon
After=default.target

[Service]
Type=simple
ExecStart=/usr/local/lib/chronos/bundle/chronos_proxy --db /home/tester/Documents/chronos.db --ca-dir /home/tester/.local/share/chronos/ca
Restart=always
RestartSec=1

[Install]
WantedBy=default.target
''';

    const validAutostart = '''[Desktop Entry]
Type=Application
Name=Chronos
Comment=Chronos em segundo plano
Exec="/usr/local/lib/chronos/bundle/chronos_app" --background
Icon=preferences-system-time
Terminal=false
X-GNOME-Autostart-enabled=true
NoDisplay=true
StartupNotify=true
StartupWMClass=com.example.chronos_app
''';

    setUp(() {
      root = Directory.systemTemp.createTempSync('chronos_l_svc_05_test_');
      store = '${root.path}/usr/local/share/chronos';
      home = '${root.path}/home/tester';
      systemdUserDir = '$home/.config/systemd/user';
      runtimeSystemdDir = '${root.path}/run/user/1000/systemd/user';
      autostartDir = '$home/.config/autostart';

      Directory(store).createSync(recursive: true);
      Directory('${root.path}/etc').createSync(recursive: true);
      Directory('${root.path}/usr/local/lib/chronos/bundle').createSync(recursive: true);
      Directory('$home/Documents').createSync(recursive: true);
      Directory(systemdUserDir).createSync(recursive: true);
      Directory(runtimeSystemdDir).createSync(recursive: true);
      Directory(autostartDir).createSync(recursive: true);
      Directory('${root.path}/var/lib/chronos/vault/tester').createSync(recursive: true);

      File('${root.path}/etc/passwd').writeAsStringSync(
        'tester:x:1000:1000::/home/tester:/bin/bash\n',
      );
      File('$store/chronos.crx').writeAsBytesSync([0x43, 0x72, 0x32, 0x34]);
      File('$store/guard.conf').writeAsStringSync(
        'EXTENSION_ID="jmbcpjljbgjabggbblfajojeahficjgi"\n'
        'FIREFOX_ADDON_ID="chronos-focus@chronos.local"\n'
        'VERSION="1.3.0"\n'
        'BLOCK_INCOGNITO=1\n'
        'BLOCK_GUEST=1\n'
        'TARGET_USER="tester"\n'
        'DB_PATH="/home/tester/Documents/chronos.db"\n',
      );
      File('${root.path}/usr/local/lib/chronos/bundle/chronos_proxy')
          .writeAsStringSync('#!/bin/sh\n');
      File('${root.path}/usr/local/lib/chronos/bundle/chronos_app')
          .writeAsStringSync('#!/bin/sh\n');

      vaultStateFile = File('${root.path}/var/lib/chronos/vault/tester/state.json');
      tamperLogFile = File('${root.path}/var/lib/chronos/vault/tester/tamper.log');
      systemctlLogFile = File('${root.path}/systemctl.log');
      privdropLogFile = File('${root.path}/privdrop.log');
    });

    tearDown(() {
      if (root.existsSync()) root.deleteSync(recursive: true);
    });

    void writeVaultState(
      String mode, {
      int nukeUntil = 0,
      Map<String, String>? files,
    }) {
      vaultStateFile.writeAsStringSync(jsonEncode({
        'snapshot': {
          'config': {
            'anti_cheat_mode': mode,
            'anti_cheat_nuke_until_utc': '$nukeUntil',
          },
        },
        'clock': {'offset': 0},
        'files': ?files,
        'updated_at': 1700000000,
      }));
    }

    ProcessResult runWatchOnce({Map<String, String>? extraEnv}) {
      return Process.runSync(
        'timeout',
        ['20', 'bash', 'system/guard/chronos-guard', 'watch', '--once'],
        environment: {
          'CHRONOS_GUARD_ROOT': root.path,
          'CHRONOS_TEST_SYSTEMCTL_LOG': systemctlLogFile.path,
          'CHRONOS_TEST_PRIVDROP_LOG': privdropLogFile.path,
          ...?extraEnv,
        },
      );
    }

    List<Map<String, dynamic>> readTamperEvents() {
      if (!tamperLogFile.existsSync()) return [];
      return tamperLogFile
          .readAsStringSync()
          .trim()
          .split('\n')
          .where((l) => l.trim().isNotEmpty)
          .map((l) => jsonDecode(l) as Map<String, dynamic>)
          .toList();
    }

    test('drop-in override.conf on chronos-proxy and chronos-app is removed, systemctl reload/restart triggered, and tamper logged', () {
      writeVaultState('CHALLENGE', files: {
        'daemon_unit': validProxyUnit,
        'autostart': validAutostart,
      });
      File('$systemdUserDir/chronos-proxy.service').writeAsStringSync(validProxyUnit);
      File('$autostartDir/chronos.desktop').writeAsStringSync(validAutostart);

      final proxyDropinDir = Directory('$systemdUserDir/chronos-proxy.service.d');
      proxyDropinDir.createSync(recursive: true);
      File('${proxyDropinDir.path}/override.conf').writeAsStringSync(
        '[Unit]\nConditionPathExists=/naoexiste_chronos_atk\n'
        '[Service]\nExecStart=\nExecStart=/bin/true\n',
      );
      final appRuntimeDropinDir = Directory('$runtimeSystemdDir/chronos-app.service.d');
      appRuntimeDropinDir.createSync(recursive: true);
      File('${appRuntimeDropinDir.path}/override.conf').writeAsStringSync(
        '[Service]\nExecStart=\nExecStart=/bin/true\n',
      );

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');

      expect(proxyDropinDir.existsSync(), isFalse,
          reason: 'chronos-proxy.service.d drop-in must be removed when AB is active');
      expect(appRuntimeDropinDir.existsSync(), isFalse,
          reason: 'chronos-app.service.d runtime drop-in must be removed when AB is active');
      expect(File('$systemdUserDir/chronos-proxy.service').readAsStringSync(), validProxyUnit);
      expect(File('$autostartDir/chronos.desktop').readAsStringSync(), validAutostart);

      final events = readTamperEvents();
      expect(events.where((e) => e['kind'] == 'unit_override').length, 1,
          reason: 'expected unit_override tamper event, got: $events');

      final sysLog = systemctlLogFile.existsSync() ? systemctlLogFile.readAsStringSync() : '';
      expect(sysLog, contains('--user --machine=tester@ daemon-reload'));
      expect(sysLog, contains('--user --machine=tester@ restart chronos-proxy.service'));

      // Second pass must be clean (no duplicate tamper spam).
      final res2 = runWatchOnce();
      expect(res2.exitCode, 0, reason: '${res2.stderr}');
      expect(readTamperEvents().where((e) => e['kind'] == 'unit_override').length, 1);
    });

    test('masked units (/dev/null symlinks) and substituted units/autostart are unmasked/restored + tamper logged', () {
      writeVaultState('CHALLENGE', files: {
        'daemon_unit': validProxyUnit,
        'autostart': validAutostart,
      });

      // Mask persistent chronos-proxy.service, runtime chronos-proxy.service, chronos-app.service, and autostart.
      Link('$systemdUserDir/chronos-proxy.service').createSync('/dev/null');
      Link('$runtimeSystemdDir/chronos-proxy.service').createSync('/dev/null');
      Link('$systemdUserDir/chronos-app.service').createSync('/dev/null');
      Link('$autostartDir/chronos.desktop').createSync('/dev/null');

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');

      expect(FileSystemEntity.isLinkSync('$systemdUserDir/chronos-proxy.service'), isFalse);
      expect(File('$systemdUserDir/chronos-proxy.service').readAsStringSync(), validProxyUnit);
      expect(FileSystemEntity.typeSync('$runtimeSystemdDir/chronos-proxy.service', followLinks: false),
          FileSystemEntityType.notFound);
      expect(FileSystemEntity.typeSync('$systemdUserDir/chronos-app.service', followLinks: false),
          FileSystemEntityType.notFound);
      expect(FileSystemEntity.isLinkSync('$autostartDir/chronos.desktop'), isFalse);
      expect(File('$autostartDir/chronos.desktop').readAsStringSync(), validAutostart);

      final events = readTamperEvents();
      expect(events.where((e) => e['kind'] == 'unit_override').length, 1);

      final sysLog = systemctlLogFile.readAsStringSync();
      expect(sysLog, contains('--user --machine=tester@ daemon-reload'));
      expect(sysLog, contains('--user --machine=tester@ restart chronos-proxy.service'));

      // Also test substituting chronos-proxy.service with a regular file running /bin/true
      // and disabling autostart with Hidden=true.
      File('$systemdUserDir/chronos-proxy.service').writeAsStringSync(
        '[Service]\nExecStart=/bin/true\n',
      );
      File('$autostartDir/chronos.desktop').writeAsStringSync(
        '[Desktop Entry]\nType=Application\nExec="/usr/local/lib/chronos/bundle/chronos_app" --background\nHidden=true\n',
      );

      final res2 = runWatchOnce();
      expect(res2.exitCode, 0, reason: '${res2.stderr}');
      expect(File('$systemdUserDir/chronos-proxy.service').readAsStringSync(), validProxyUnit);
      expect(File('$autostartDir/chronos.desktop').readAsStringSync(), validAutostart);
      expect(readTamperEvents().where((e) => e['kind'] == 'unit_override').length, 2);
    });

    test('masked chronos-proxy.service without vault unit copy or bundle is still unmasked', () {
      writeVaultState('CHALLENGE');
      File('${root.path}/usr/local/lib/chronos/bundle/chronos_proxy').deleteSync();
      Link('$systemdUserDir/chronos-proxy.service').createSync('/dev/null');

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');

      expect(
        FileSystemEntity.typeSync('$systemdUserDir/chronos-proxy.service', followLinks: false),
        FileSystemEntityType.notFound,
      );
      expect(readTamperEvents().where((e) => e['kind'] == 'unit_override').length, 1);
    });

    test('with AB OFF, drop-ins, masks and overrides are untouched and no tamper is logged', () {
      writeVaultState('OFF');

      final proxyDropinDir = Directory('$systemdUserDir/chronos-proxy.service.d');
      proxyDropinDir.createSync(recursive: true);
      final dropinFile = File('${proxyDropinDir.path}/override.conf')
        ..writeAsStringSync('[Service]\nExecStart=\nExecStart=/bin/true\n');
      Link('$systemdUserDir/chronos-app.service').createSync('/dev/null');
      File('$autostartDir/chronos.desktop').writeAsStringSync('[Desktop Entry]\nHidden=true\n');

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');

      expect(dropinFile.existsSync(), isTrue);
      expect(FileSystemEntity.isLinkSync('$systemdUserDir/chronos-app.service'), isTrue);
      expect(File('$autostartDir/chronos.desktop').readAsStringSync(), contains('Hidden=true'));
      expect(readTamperEvents(), isEmpty);
      expect(systemctlLogFile.existsSync(), isFalse);
    });

    test('(a) symlinked ~/.config/systemd/user -> fake /etc/systemd/system with deleted unit creates nothing at target, restores real dir + unit, logs tamper & privdrop', () {
      writeVaultState('CHALLENGE', files: {
        'daemon_unit': validProxyUnit,
        'autostart': validAutostart,
      });
      File('$autostartDir/chronos.desktop').writeAsStringSync(validAutostart);

      // Simulate attack: rm -rf ~/.config/systemd/user && ln -s /etc/systemd/system ~/.config/systemd/user
      Directory(systemdUserDir).deleteSync(recursive: true);
      final fakeEtcSystemd = Directory('${root.path}/etc/systemd/system')..createSync(recursive: true);
      final sentinel = File('${fakeEtcSystemd.path}/keep.service')..writeAsStringSync('[Unit]\nDescription=System\n');
      Link(systemdUserDir).createSync(fakeEtcSystemd.path);

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');

      // Nothing created or modified in the symlink target!
      expect(File('${fakeEtcSystemd.path}/chronos-proxy.service').existsSync(), isFalse);
      expect(sentinel.existsSync(), isTrue);
      expect(sentinel.readAsStringSync(), '[Unit]\nDescription=System\n');

      // Symlink replaced with real directory and valid chronos-proxy.service restored.
      expect(FileSystemEntity.isLinkSync(systemdUserDir), isFalse);
      expect(FileSystemEntity.isDirectorySync(systemdUserDir), isTrue);
      expect(File('$systemdUserDir/chronos-proxy.service').readAsStringSync(), validProxyUnit);

      expect(readTamperEvents().where((e) => e['kind'] == 'unit_override').length, 1);
      final privLog = privdropLogFile.existsSync() ? privdropLogFile.readAsStringSync() : '';
      expect(privLog, contains('setpriv --reuid=1000 --regid=1000 --init-groups --'));
      expect(privLog, contains('_user-units-fix'));
    });

    test('(b) symlinked chronos-proxy.service.d -> outside dir removes only the symlink and keeps target intact', () {
      writeVaultState('CHALLENGE', files: {
        'daemon_unit': validProxyUnit,
        'autostart': validAutostart,
      });
      File('$systemdUserDir/chronos-proxy.service').writeAsStringSync(validProxyUnit);
      File('$autostartDir/chronos.desktop').writeAsStringSync(validAutostart);

      final outsideDropin = Directory('${root.path}/etc/outside_dropin')..createSync(recursive: true);
      final keepConf = File('${outsideDropin.path}/important.conf')..writeAsStringSync('KEEP_ME=1\n');
      Link('$systemdUserDir/chronos-proxy.service.d').createSync(outsideDropin.path);

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');

      expect(
        FileSystemEntity.typeSync('$systemdUserDir/chronos-proxy.service.d', followLinks: false),
        FileSystemEntityType.notFound,
      );
      expect(outsideDropin.existsSync(), isTrue);
      expect(keepConf.existsSync(), isTrue);
      expect(keepConf.readAsStringSync(), 'KEEP_ME=1\n');

      expect(readTamperEvents().where((e) => e['kind'] == 'unit_override').length, 1);
      final sysLog = systemctlLogFile.existsSync() ? systemctlLogFile.readAsStringSync() : '';
      expect(sysLog, contains('--user --machine=tester@ daemon-reload'));
      expect(sysLog, contains('--user --machine=tester@ restart chronos-proxy.service'));
      final privLog = privdropLogFile.existsSync() ? privdropLogFile.readAsStringSync() : '';
      expect(privLog, contains('setpriv --reuid=1000 --regid=1000 --init-groups --'));
      expect(privLog, contains('_user-units-fix'));
    });

    test('(c) symlinked ~/.config/autostart -> outside dir removes only the symlink, keeps target intact, restores real dir + desktop', () {
      writeVaultState('CHALLENGE', files: {
        'daemon_unit': validProxyUnit,
        'autostart': validAutostart,
      });
      File('$systemdUserDir/chronos-proxy.service').writeAsStringSync(validProxyUnit);

      Directory(autostartDir).deleteSync(recursive: true);
      final outsideAutostart = Directory('${root.path}/etc/outside_autostart')..createSync(recursive: true);
      final keepDesktop = File('${outsideAutostart.path}/keep.desktop')..writeAsStringSync('[Desktop Entry]\nName=Keep\n');
      Link(autostartDir).createSync(outsideAutostart.path);

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');

      expect(File('${outsideAutostart.path}/chronos.desktop').existsSync(), isFalse);
      expect(keepDesktop.existsSync(), isTrue);
      expect(keepDesktop.readAsStringSync(), '[Desktop Entry]\nName=Keep\n');

      expect(FileSystemEntity.isLinkSync(autostartDir), isFalse);
      expect(FileSystemEntity.isDirectorySync(autostartDir), isTrue);
      expect(File('$autostartDir/chronos.desktop').readAsStringSync(), validAutostart);

      expect(readTamperEvents().where((e) => e['kind'] == 'unit_override').length, 1);
      final privLog = privdropLogFile.existsSync() ? privdropLogFile.readAsStringSync() : '';
      expect(privLog, contains('setpriv --reuid=1000 --regid=1000 --init-groups --'));
      expect(privLog, contains('_user-units-fix'));
    });

    test('(d) intermediate ~/.config symlink -> outside dir and symlink inside drop-in do not touch targets', () {
      writeVaultState('CHALLENGE', files: {
        'daemon_unit': validProxyUnit,
        'autostart': validAutostart,
      });

      final outsideEtc = Directory('${root.path}/etc/outside_config')..createSync(recursive: true);
      final outsideSecret = File('${outsideEtc.path}/shadow_copy')..writeAsStringSync('SECRET=keep\n');
      Directory('$home/.config').deleteSync(recursive: true);
      Link('$home/.config').createSync(outsideEtc.path);

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');

      expect(File('${outsideEtc.path}/systemd/user/chronos-proxy.service').existsSync(), isFalse);
      expect(File('${outsideEtc.path}/autostart/chronos.desktop').existsSync(), isFalse);
      expect(outsideSecret.readAsStringSync(), 'SECRET=keep\n');
      expect(FileSystemEntity.isLinkSync('$home/.config'), isFalse);
      expect(File('$systemdUserDir/chronos-proxy.service').readAsStringSync(), validProxyUnit);
      expect(File('$autostartDir/chronos.desktop').readAsStringSync(), validAutostart);
      expect(readTamperEvents().where((e) => e['kind'] == 'unit_override').length, 1);

      // Now test a real drop-in dir containing a symlink to an outside file, plus a symlinked runtime systemd/user dir.
      final dropinDir = Directory('$systemdUserDir/chronos-proxy.service.d')..createSync(recursive: true);
      Link('${dropinDir.path}/evil.conf').createSync(outsideSecret.path);

      final outsideRuntimeTarget = Directory('${root.path}/etc/outside_runtime')..createSync(recursive: true);
      final keepRuntime = File('${outsideRuntimeTarget.path}/keep.txt')..writeAsStringSync('RUNTIME_KEEP\n');
      Directory(runtimeSystemdDir).deleteSync(recursive: true);
      Link(runtimeSystemdDir).createSync(outsideRuntimeTarget.path);

      final res2 = runWatchOnce();
      expect(res2.exitCode, 0, reason: '${res2.stderr}');

      expect(dropinDir.existsSync(), isFalse);
      expect(FileSystemEntity.typeSync(runtimeSystemdDir, followLinks: false), FileSystemEntityType.notFound);
      expect(outsideSecret.existsSync(), isTrue);
      expect(outsideSecret.readAsStringSync(), 'SECRET=keep\n');
      expect(keepRuntime.existsSync(), isTrue);
      expect(keepRuntime.readAsStringSync(), 'RUNTIME_KEEP\n');
      expect(readTamperEvents().where((e) => e['kind'] == 'unit_override').length, 2);
    });

    test('(e) fail-closed if user uid/gid missing, _user-units-fix O_NOFOLLOW standalone, and no root home-write helper', () async {
      writeVaultState('CHALLENGE', files: {
        'daemon_unit': validProxyUnit,
        'autostart': validAutostart,
      });
      File('$systemdUserDir/chronos-proxy.service').writeAsStringSync(validProxyUnit);
      File('$autostartDir/chronos.desktop').writeAsStringSync(validAutostart);

      // Remove user from fake /etc/passwd -> must fail closed and leave drop-in/home untouched.
      File('${root.path}/etc/passwd').writeAsStringSync('');
      final dropinDir = Directory('$systemdUserDir/chronos-proxy.service.d')..createSync(recursive: true);
      File('${dropinDir.path}/override.conf').writeAsStringSync('[Service]\nExecStart=\n');

      final res = runWatchOnce();
      expect(res.exitCode, 0, reason: '${res.stderr}');
      expect(dropinDir.existsSync(), isTrue);
      expect(privdropLogFile.existsSync(), isFalse);

      // Direct execution of _user-units-fix helper with symlinked ~/.config/systemd/user.
      final outsideDir = Directory('${root.path}/etc/outside_direct')..createSync(recursive: true);
      final outsideFile = File('${outsideDir.path}/untouched')..writeAsStringSync('SAFE\n');
      Directory(systemdUserDir).deleteSync(recursive: true);
      Link(systemdUserDir).createSync(outsideDir.path);

      final payload = jsonEncode({
        'user_home': home,
        'runtime_bases': ['${root.path}/run/user/1000'],
        'bundle_proxy_exists': true,
        'bundle_app_exists': true,
        'proxy_unit_content': validProxyUnit,
        'autostart_content': validAutostart,
      });
      final proc = await Process.start(
        'bash',
        ['system/guard/chronos-guard', '_user-units-fix'],
        environment: {'CHRONOS_GUARD_ROOT': root.path},
      );
      proc.stdin.write(payload);
      await proc.stdin.close();
      final outStr = await proc.stdout.transform(utf8.decoder).join();
      final errStr = await proc.stderr.transform(utf8.decoder).join();
      final code = await proc.exitCode;
      expect(code, 0, reason: errStr);
      final decoded = jsonDecode(outStr) as Map<String, dynamic>;
      expect(decoded['removed'], contains(systemdUserDir));
      expect(outsideFile.readAsStringSync(), 'SAFE\n');
      expect(File('${outsideDir.path}/chronos-proxy.service').existsSync(), isFalse);
      expect(FileSystemEntity.isLinkSync(systemdUserDir), isFalse);
      expect(File('$systemdUserDir/chronos-proxy.service').readAsStringSync(), validProxyUnit);

      // Verify root home-write helper was removed and setpriv --reuid/--regid/--init-groups is wired.
      final guardSrc = File('system/guard/chronos-guard').readAsStringSync();
      expect(guardSrc, isNot(contains('guard_write_user_file_atomic')));
      expect(guardSrc, contains('setpriv --reuid="\$uid" --regid="\$gid" --init-groups --'));
    });
  });
}
