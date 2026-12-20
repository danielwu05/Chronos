import 'dart:io';

import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/app_lifecycle_service.dart';
import 'package:chronos_app/services/app_version.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  tearDown(() {
    PlatformServices.setTestOverride(null);
  });

  test('2a(a): unit/autostart/.desktop use root-only bundle with Guard, home without Guard, never bundle in DEV', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_2a_paths_');
    addTearDown(() => tmp.deleteSync(recursive: true));

    final fakeHome = Directory('${tmp.path}/home')..createSync(recursive: true);
    final fakeProxySrc = File('${tmp.path}/src/chronos_proxy')
      ..createSync(recursive: true)
      ..writeAsStringSync('proxy-bin');
    final homeAppExe = '${fakeHome.path}/.local/share/chronos/app/current/chronos_app';
    final dbPath = '${fakeHome.path}/Documents/chronos.db';

    // Fake Guard + bundle on disk so path-based checks work too.
    final fakeGuardBin = File('${tmp.path}/guard/chronos-guard')
      ..createSync(recursive: true)
      ..writeAsStringSync('#!/bin/sh\n');
    final fakeBundleDir = Directory('${tmp.path}/guard/bundle')..createSync(recursive: true);
    File('${fakeBundleDir.path}/chronos_app').writeAsStringSync('app');
    File('${fakeBundleDir.path}/chronos_proxy').writeAsStringSync('proxy');

    // 1. With Guard installed (release): unit, autostart, and menu .desktop point to /usr/local/lib/chronos/bundle/...
    // and daemon does NOT copy chronos_proxy to ~/.local/share/chronos/bin.
    final withGuard = await ChronosDaemonService.prepareDaemonServiceFiles(
      dbPath: dbPath,
      homeOverride: fakeHome.path,
      isDevOverride: false,
      guardBinaryPathOverride: fakeGuardBin.path,
      bundleDirOverride: fakeBundleDir.path,
      srcProxyPathOverride: fakeProxySrc.path,
    );
    expect(withGuard.proxyExePath, '/usr/local/lib/chronos/bundle/chronos_proxy');
    expect(
      File('${fakeHome.path}/.local/share/chronos/bin/chronos_proxy').existsSync(),
      isFalse,
      reason: 'daemon must not copy proxy to home bin when Guard bundle is installed',
    );
    final unitText = File('${fakeHome.path}/.config/systemd/user/chronos-proxy.service').readAsStringSync();
    expect(unitText, contains('ExecStart=/usr/local/lib/chronos/bundle/chronos_proxy --db $dbPath --ca-dir ${fakeHome.path}/.local/share/chronos/ca'));

    PlatformServices.setTestOverride(LinuxPlatformServices());
    await AppLifecycleService.instance.start(
      isLinuxOverride: true,
      isWindowsOverride: false,
      isDevOverride: false,
      envOverride: {'HOME': fakeHome.path},
      executablePathOverride: homeAppExe,
      guardBinaryPathOverride: fakeGuardBin.path,
      bundleDirOverride: fakeBundleDir.path,
      setPreventCloseOverride: (_) async {},
      addWindowListenerOverride: (_) {},
      initTrayOverride: () async {},
      skipTimersForTest: true,
    );
    final autostartText = File('${fakeHome.path}/.config/autostart/chronos.desktop').readAsStringSync();
    final menuText = File('${fakeHome.path}/.local/share/applications/chronos.desktop').readAsStringSync();
    expect(autostartText, contains('Exec="/usr/local/lib/chronos/bundle/chronos_app" --background'));
    expect(autostartText, contains('StartupNotify=true'));
    expect(autostartText, contains('StartupWMClass=com.example.chronos_app'));
    expect(menuText, contains('Exec="/usr/local/lib/chronos/bundle/chronos_app"'));
    expect(menuText, contains('StartupNotify=true'));
    expect(menuText, contains('StartupWMClass=com.example.chronos_app'));

    // 2. Without Guard installed (release): keeps home paths unchanged and copies proxy to bin/.
    final noGuard = await ChronosDaemonService.prepareDaemonServiceFiles(
      dbPath: dbPath,
      homeOverride: fakeHome.path,
      isDevOverride: false,
      guardInstalledOverride: false,
      srcProxyPathOverride: fakeProxySrc.path,
    );
    expect(noGuard.proxyExePath, '${fakeHome.path}/.local/share/chronos/bin/chronos_proxy');
    expect(File('${fakeHome.path}/.local/share/chronos/bin/chronos_proxy').existsSync(), isTrue);
    expect(
      File('${fakeHome.path}/.config/systemd/user/chronos-proxy.service').readAsStringSync(),
      contains('ExecStart=${fakeHome.path}/.local/share/chronos/bin/chronos_proxy '),
    );

    await AppLifecycleService.instance.start(
      isLinuxOverride: true,
      isWindowsOverride: false,
      isDevOverride: false,
      envOverride: {'HOME': fakeHome.path},
      executablePathOverride: homeAppExe,
      guardInstalledOverride: false,
      setPreventCloseOverride: (_) async {},
      addWindowListenerOverride: (_) {},
      initTrayOverride: () async {},
      skipTimersForTest: true,
    );
    expect(
      File('${fakeHome.path}/.config/autostart/chronos.desktop').readAsStringSync(),
      contains('Exec="$homeAppExe" --background'),
    );
    expect(
      File('${fakeHome.path}/.local/share/applications/chronos.desktop').readAsStringSync(),
      contains('Exec="$homeAppExe"'),
    );

    // 3. DEV mode: NEVER uses root-only bundle even when Guard is installed.
    final devRes = await ChronosDaemonService.prepareDaemonServiceFiles(
      dbPath: '${fakeHome.path}/Documents/chronos-dev.db',
      homeOverride: fakeHome.path,
      isDevOverride: true,
      guardBinaryPathOverride: fakeGuardBin.path,
      bundleDirOverride: fakeBundleDir.path,
      srcProxyPathOverride: fakeProxySrc.path,
    );
    expect(devRes.proxyExePath, '${fakeHome.path}/.local/share/chronos-dev/bin/chronos_proxy');
    expect(devRes.proxyExePath, isNot(contains('/usr/local/lib/chronos/bundle')));
    expect(
      LinuxPlatformServices.resolveLaunchExecutablePath(
        executablePath: '/workspace/build/linux/x64/debug/bundle/chronos_app',
        isDevOverride: true,
        guardBinaryPathOverride: fakeGuardBin.path,
        bundleDirOverride: fakeBundleDir.path,
      ),
      '/workspace/build/linux/x64/debug/bundle/chronos_app',
    );
    expect(
      isRunningFromInstallRoot(
        executablePath: '/usr/local/lib/chronos/bundle/chronos_app',
        homeOverride: fakeHome.path,
      ),
      isTrue,
    );
  });
  Directory makeFakeBundle(Directory root) {
    final bundle = Directory('${root.path}/src_bundle')..createSync(recursive: true);
    File('${bundle.path}/chronos_app').writeAsStringSync('#!/bin/sh\necho app\n');
    File('${bundle.path}/chronos_proxy').writeAsStringSync('#!/bin/sh\necho proxy\n');
    File('${bundle.path}/lib/libflutter_linux_gtk.so')
      ..createSync(recursive: true)
      ..writeAsStringSync('so');
    File('${bundle.path}/data/flutter_assets/AssetManifest.json')
      ..createSync(recursive: true)
      ..writeAsStringSync('{}');
    Process.runSync('chmod', ['0755', '${bundle.path}/chronos_app', '${bundle.path}/chronos_proxy']);
    return bundle;
  }

  Directory makeFakeStaging(Directory root) {
    final stage = Directory('${root.path}/staging')..createSync(recursive: true);
    File('system/guard/install-guard.sh').copySync('${stage.path}/install-guard.sh');
    File('system/guard/chronos-guard').copySync('${stage.path}/chronos-guard');
    File('${stage.path}/chronos.crx').writeAsStringSync('Cr24fake');
    File('${stage.path}/guard.conf').writeAsStringSync(
      'EXTENSION_ID="jmbcpjljbgjabggbblfajojeahficjgi"\nVERSION="1.3.0"\nTARGET_USER="tester"\n',
    );
    return stage;
  }

  test('2a(d): install-guard.sh copies bundle atomically into DESTDIR with expected perms', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_2a_install_guard_');
    addTearDown(() => tmp.deleteSync(recursive: true));

    final dest = Directory('${tmp.path}/dest')..createSync();
    final fakeHome = Directory('${tmp.path}/home/tester')..createSync(recursive: true);
    final bundle = makeFakeBundle(tmp);
    final stage = makeFakeStaging(tmp);

    final res = await Process.run(
      'bash',
      [
        '${stage.path}/install-guard.sh',
        Platform.environment['USER'] ?? 'tester',
        stage.path,
        bundle.path,
      ],
      environment: {
        ...Platform.environment,
        'DESTDIR': dest.path,
        'CHRONOS_TARGET_HOME': fakeHome.path,
      },
    );
    expect(res.exitCode, 0, reason: 'stderr: ${res.stderr}\nstdout: ${res.stdout}');

    final installedBundle = '${dest.path}/usr/local/lib/chronos/bundle';
    expect(File('$installedBundle/chronos_app').existsSync(), isTrue);
    expect(File('$installedBundle/chronos_proxy').existsSync(), isTrue);
    expect(File('$installedBundle/lib/libflutter_linux_gtk.so').existsSync(), isTrue);
    expect(File('$installedBundle/data/flutter_assets/AssetManifest.json').existsSync(), isTrue);

    String modeOf(String p) =>
        (Process.runSync('stat', ['-c', '%a', p]).stdout as String).trim();

    expect(modeOf(installedBundle), '755');
    expect(modeOf('$installedBundle/lib'), '755');
    expect(modeOf('$installedBundle/data'), '755');
    expect(modeOf('$installedBundle/chronos_app'), '755');
    expect(modeOf('$installedBundle/chronos_proxy'), '755');
    expect(modeOf('$installedBundle/lib/libflutter_linux_gtk.so'), '644');
    expect(modeOf('$installedBundle/data/flutter_assets/AssetManifest.json'), '644');
  });

  test('2a(e): install-guard.sh cleans leftover bundle.new and reinstalls cleanly', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_2a_partial_bundle_');
    addTearDown(() => tmp.deleteSync(recursive: true));

    final dest = Directory('${tmp.path}/dest')..createSync();
    final fakeHome = Directory('${tmp.path}/home/tester')..createSync(recursive: true);
    final bundle = makeFakeBundle(tmp);
    final stage = makeFakeStaging(tmp);

    final staleNew = Directory('${dest.path}/usr/local/lib/chronos/bundle.new')
      ..createSync(recursive: true);
    File('${staleNew.path}/stale_partial').writeAsStringSync('garbage');
    final existing = Directory('${dest.path}/usr/local/lib/chronos/bundle')
      ..createSync(recursive: true);
    File('${existing.path}/old_only').writeAsStringSync('old');

    final res = await Process.run(
      'bash',
      [
        '${stage.path}/install-guard.sh',
        Platform.environment['USER'] ?? 'tester',
        stage.path,
        bundle.path,
      ],
      environment: {
        ...Platform.environment,
        'DESTDIR': dest.path,
        'CHRONOS_TARGET_HOME': fakeHome.path,
      },
    );
    expect(res.exitCode, 0, reason: 'stderr: ${res.stderr}\nstdout: ${res.stdout}');

    final installedBundle = '${dest.path}/usr/local/lib/chronos/bundle';
    expect(Directory('$installedBundle.new').existsSync(), isFalse);
    expect(Directory('$installedBundle.old').existsSync(), isFalse);
    expect(File('$installedBundle/stale_partial').existsSync(), isFalse);
    expect(File('$installedBundle/old_only').existsSync(), isFalse);
    expect(File('$installedBundle/chronos_app').existsSync(), isTrue);
    expect(File('$installedBundle/chronos_proxy').existsSync(), isTrue);
  });
}
