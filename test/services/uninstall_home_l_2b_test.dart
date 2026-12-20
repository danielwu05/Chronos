import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/app_version.dart';
import 'package:chronos_app/services/update_service.dart';
import 'package:chronos_app/src/rust/api/updater.dart';
import 'package:flutter_test/flutter_test.dart';

class _FakeGithub {
  late HttpServer server;
  Map<String, dynamic> release = {};
  final Map<String, List<int>> files = {};

  String get base => 'http://127.0.0.1:${server.port}';

  Future<void> start() async {
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((req) async {
      final path = req.uri.path;
      if (path == '/repos/o/r/releases/latest') {
        req.response.headers.contentType = ContentType.json;
        req.response.write(jsonEncode(release));
      } else if (files.containsKey(path)) {
        req.response.add(files[path]!);
      } else {
        req.response.statusCode = 404;
      }
      await req.response.close();
    });
  }

  void publish({required String tag, required String archiveName}) {
    release = {
      'tag_name': tag,
      'draft': false,
      'prerelease': false,
      'body': 'notas',
      'assets': [
        for (final name in [archiveName, 'latest.json', 'latest.json.sig'])
          {'name': name, 'browser_download_url': '$base/dl/$name'},
      ],
    };
  }
}

void main() {
  late Directory tmp;

  setUp(() {
    tmp = Directory.systemTemp.createTempSync('chronos_2b_test_');
  });

  tearDown(() {
    if (tmp.existsSync()) tmp.deleteSync(recursive: true);
  });

  ({String privPem, String pubB64}) generateTestKeypair() {
    final priv = '${tmp.path}/test_priv.pem';
    final pubDer = '${tmp.path}/test_pub.der';
    final gen = Process.runSync('openssl', ['genpkey', '-algorithm', 'ed25519', '-out', priv]);
    expect(gen.exitCode, 0, reason: '${gen.stderr}');
    final exp = Process.runSync('openssl', ['pkey', '-in', priv, '-pubout', '-outform', 'DER', '-out', pubDer]);
    expect(exp.exitCode, 0, reason: '${exp.stderr}');
    final der = File(pubDer).readAsBytesSync();
    // SubjectPublicKeyInfo for Ed25519 is 12-byte header + 32-byte raw public key.
    expect(der.length, 44);
    return (privPem: priv, pubB64: base64Encode(der.sublist(12)));
  }

  String signFileB64(String privPem, String filePath) {
    final sigBin = '$filePath.sigbin';
    final res = Process.runSync('openssl', [
      'pkeyutl',
      '-sign',
      '-inkey',
      privPem,
      '-rawin',
      '-in',
      filePath,
      '-out',
      sigBin,
    ]);
    expect(res.exitCode, 0, reason: '${res.stderr}');
    final b64 = base64Encode(File(sigBin).readAsBytesSync());
    File(sigBin).deleteSync();
    return b64;
  }

  String sha256OfFile(String path) {
    final res = Process.runSync('sha256sum', [path]);
    expect(res.exitCode, 0, reason: '${res.stderr}');
    return (res.stdout as String).trim().split(RegExp(r'\s+')).first;
  }

  Directory makeBundleDir(String path, {required String marker, bool complete = true}) {
    final dir = Directory(path)..createSync(recursive: true);
    File('${dir.path}/chronos_app').writeAsStringSync('#!/bin/sh\necho $marker\n');
    if (complete) {
      File('${dir.path}/chronos_proxy').writeAsStringSync('#!/bin/sh\necho proxy-$marker\n');
    }
    File('${dir.path}/lib/libflutter_linux_gtk.so')
      ..createSync(recursive: true)
      ..writeAsStringSync('so-$marker');
    File('${dir.path}/data/chronos_assets/chronos_extension/manifest.json')
      ..createSync(recursive: true)
      ..writeAsStringSync('{"version":"1.0.0"}');
    File('${dir.path}/data/chronos_assets/system/guard/chronos-guard')
      ..createSync(recursive: true)
      ..writeAsStringSync(File('system/guard/chronos-guard').readAsStringSync());
    Process.runSync('chmod', ['0755', '${dir.path}/chronos_app']);
    if (complete) Process.runSync('chmod', ['0755', '${dir.path}/chronos_proxy']);
    return dir;
  }

  ({File tarball, File manifest, File sig}) makeSignedRelease({
    required String dirPath,
    required String version,
    required String marker,
    required String privPem,
    bool complete = true,
    bool corruptTarballAfterSign = false,
    bool garbageTarballBeforeSign = false,
  }) {
    final work = Directory(dirPath)..createSync(recursive: true);
    final archiveName = 'chronos-linux-x64-$version.tar.gz';
    final tarball = File('${work.path}/$archiveName');

    if (garbageTarballBeforeSign) {
      tarball.writeAsStringSync('not-a-valid-gzip-tarball-$version');
    } else {
      final src = makeBundleDir('${work.path}/src', marker: marker, complete: complete);
      final tarRes = Process.runSync('tar', ['-czf', tarball.path, '-C', src.path, '.']);
      expect(tarRes.exitCode, 0, reason: '${tarRes.stderr}');
      src.deleteSync(recursive: true);
    }

    final sha = sha256OfFile(tarball.path);
    final size = tarball.lengthSync();
    final manifestFile = File('${work.path}/latest.json')
      ..writeAsStringSync(jsonEncode({
        'version': version,
        'published_at': '2026-12-13T16:00:00Z',
        'notes': 'Release $version',
        'guard_sha256': '',
        'assets': {
          'linux-x64': {
            'name': archiveName,
            'sha256': sha,
            'size': size,
          },
        },
      }));
    final sigFile = File('${work.path}/latest.json.sig')
      ..writeAsStringSync('${signFileB64(privPem, manifestFile.path)}\n');

    if (corruptTarballAfterSign) {
      tarball.writeAsStringSync('tampered-after-sign');
    }
    return (tarball: tarball, manifest: manifestFile, sig: sigFile);
  }

  ({Directory dest, Directory home, Directory stage, File bundleApp, File vaultState, File db}) setupGuardEnv({
    required String name,
    String installedVersion = '1.3.0',
    String marker = 'root-v1.3.0',
    String antiCheatMode = 'OFF',
  }) {
    final root = Directory('${tmp.path}/$name')..createSync(recursive: true);
    final dest = Directory('${root.path}/dest')..createSync(recursive: true);
    final home = Directory('${root.path}/home/tester')..createSync(recursive: true);
    Directory('${home.path}/Documents').createSync(recursive: true);

    final store = Directory('${dest.path}/usr/local/share/chronos')..createSync(recursive: true);
    File('${store.path}/chronos.crx').writeAsStringSync('Cr24fake');
    File('${store.path}/guard.conf').writeAsStringSync(
      'EXTENSION_ID="jmbcpjljbgjabggbblfajojeahficjgi"\n'
      'FIREFOX_ADDON_ID="chronos-focus@chronos.local"\n'
      'VERSION="$installedVersion"\n'
      'APP_VERSION="$installedVersion"\n'
      'TARGET_USER="tester"\n'
      'DB_PATH="${home.path}/Documents/chronos.db"\n',
    );

    final bundleDir = makeBundleDir('${dest.path}/usr/local/lib/chronos/bundle', marker: marker);
    File('${bundleDir.path}/.version').writeAsStringSync('$installedVersion\n');

    final stage = Directory('${root.path}/staging')..createSync(recursive: true);
    File('system/guard/install-guard.sh').copySync('${stage.path}/install-guard.sh');
    File('system/guard/chronos-guard').copySync('${stage.path}/chronos-guard');
    File('${stage.path}/chronos.crx').writeAsStringSync('Cr24fake');
    File('${stage.path}/guard.conf').writeAsStringSync(
      'EXTENSION_ID="jmbcpjljbgjabggbblfajojeahficjgi"\n'
      'VERSION="$installedVersion"\n'
      'TARGET_USER="tester"\n'
      'DB_PATH="${home.path}/Documents/chronos.db"\n',
    );

    final vaultDir = Directory('${dest.path}/var/lib/chronos/vault/tester')..createSync(recursive: true);
    final vaultState = File('${vaultDir.path}/state.json')
      ..writeAsStringSync(jsonEncode({
        'snapshot': {
          'config': {
            'anti_cheat_mode': antiCheatMode,
            'anti_cheat_nuke_until_utc': '0',
          },
        },
      }));

    final db = File('${home.path}/Documents/chronos.db');
    final py = Process.runSync('python3', [
      '-c',
      'import sqlite3, sys; c=sqlite3.connect(sys.argv[1]); '
          'c.execute("CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL)"); '
          'c.execute("INSERT INTO app_config VALUES (\'anti_cheat_mode\', ?, 0)", (sys.argv[2],)); '
          'c.execute("INSERT INTO app_config VALUES (\'anti_cheat_nuke_until_utc\', \'0\', 0)"); '
          'c.commit(); c.close()',
      db.path,
      antiCheatMode,
    ]);
    expect(py.exitCode, 0, reason: '${py.stderr}');

    return (
      dest: dest,
      home: home,
      stage: stage,
      bundleApp: File('${bundleDir.path}/chronos_app'),
      vaultState: vaultState,
      db: db,
    );
  }

  void setAntiCheat(File vaultState, File db, String mode) {
    vaultState.writeAsStringSync(jsonEncode({
      'snapshot': {
        'config': {
          'anti_cheat_mode': mode,
          'anti_cheat_nuke_until_utc': '0',
        },
      },
    }));
    final py = Process.runSync('python3', [
      '-c',
      'import sqlite3, sys; c=sqlite3.connect(sys.argv[1]); '
          'c.execute("UPDATE app_config SET value=? WHERE key=\'anti_cheat_mode\'", (sys.argv[2],)); '
          'c.commit(); c.close()',
      db.path,
      mode,
    ]);
    expect(py.exitCode, 0, reason: '${py.stderr}');
  }

  test('2b(ressalva 2a): AB ligado + install-guard.sh com bundle do home sem assinatura recusa e mantém bundle root atual', () {
    final env = setupGuardEnv(name: 'ressalva_2a', antiCheatMode: 'CHALLENGE', marker: 'root-legit');
    final homeCurrent = makeBundleDir('${env.home.path}/.local/share/chronos/app/current', marker: 'evil-home');

    // Attempt install-guard.sh picking up unsigned $TARGET_HOME/.local/share/chronos/app/current with AB ON.
    final res = Process.runSync(
      'bash',
      [
        '${env.stage.path}/install-guard.sh',
        'tester',
        env.stage.path,
      ],
      environment: {
        ...Platform.environment,
        'DESTDIR': env.dest.path,
        'CHRONOS_TARGET_HOME': env.home.path,
      },
    );
    expect(res.exitCode, isNot(0), reason: 'AB ON must refuse unsigned home bundle');
    expect(env.bundleApp.readAsStringSync(), contains('root-legit'));
    expect(env.bundleApp.readAsStringSync(), isNot(contains('evil-home')));

    // Even passing the home directory explicitly via $3 must be refused when AB is ON.
    final resExplicit = Process.runSync(
      'bash',
      [
        '${env.stage.path}/install-guard.sh',
        'tester',
        env.stage.path,
        homeCurrent.path,
      ],
      environment: {
        ...Platform.environment,
        'DESTDIR': env.dest.path,
        'CHRONOS_TARGET_HOME': env.home.path,
      },
    );
    expect(resExplicit.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-legit'));

    // With AB ON + validly signed tarball -> succeeds and updates root bundle atomically.
    final keys = generateTestKeypair();
    final rel = makeSignedRelease(
      dirPath: '${tmp.path}/rel_install_ab',
      version: '1.4.0',
      marker: 'signed-1.4.0',
      privPem: keys.privPem,
    );
    final resSigned = Process.runSync(
      'bash',
      [
        '${env.stage.path}/install-guard.sh',
        'tester',
        env.stage.path,
        rel.tarball.path,
      ],
      environment: {
        ...Platform.environment,
        'DESTDIR': env.dest.path,
        'CHRONOS_TARGET_HOME': env.home.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
      },
    );
    expect(resSigned.exitCode, 0, reason: 'stderr: ${resSigned.stderr}\nstdout: ${resSigned.stdout}');
    expect(env.bundleApp.readAsStringSync(), contains('signed-1.4.0'));

    // Without AB -> directory bundle from home still works as before.
    setAntiCheat(env.vaultState, env.db, 'OFF');
    final resOff = Process.runSync(
      'bash',
      [
        '${env.stage.path}/install-guard.sh',
        'tester',
        env.stage.path,
      ],
      environment: {
        ...Platform.environment,
        'DESTDIR': env.dest.path,
        'CHRONOS_TARGET_HOME': env.home.path,
      },
    );
    expect(resOff.exitCode, 0, reason: 'stderr: ${resOff.stderr}\nstdout: ${resOff.stdout}');
    expect(env.bundleApp.readAsStringSync(), contains('evil-home'));
  });

  test('2b: update-app verifica assinatura com PUBKEY_B64 real e recusa assinatura inválida ou ausente', () {
    final env = setupGuardEnv(name: 'sig_real', antiCheatMode: 'CHALLENGE', marker: 'root-v1.3.0');
    final foreignKeys = generateTestKeypair();
    final foreignRel = makeSignedRelease(
      dirPath: '${tmp.path}/foreign_rel',
      version: '1.4.0',
      marker: 'foreign-1.4.0',
      privPem: foreignKeys.privPem,
    );

    // 1. Foreign key signature must be rejected by embedded PUBKEY_B64.
    final resForeign = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', foreignRel.tarball.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
      },
    );
    expect(resForeign.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));

    // 2. Missing signature/manifest must be rejected.
    final noSigTar = File('${tmp.path}/nosig/chronos-linux-x64-1.4.0.tar.gz')
      ..createSync(recursive: true)
      ..writeAsBytesSync(foreignRel.tarball.readAsBytesSync());
    final resNoSig = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', noSigTar.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
      },
    );
    expect(resNoSig.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));

    // 3. Real release signature fixture from rust/src/api/updater.rs:211 passes Ed25519
    // verification (and fails later at missing linux-x64 asset, NOT signature mismatch).
    final realDir = Directory('${tmp.path}/real_fixture')..createSync();
    final dummyTar = File('${realDir.path}/chronos-linux-x64-0.0.1.tar.gz')..writeAsStringSync('dummy');
    final realManifest = File('${realDir.path}/latest.json')
      ..writeAsStringSync('{"version":"0.0.1","assets":{}}');
    final realSig = File('${realDir.path}/latest.json.sig')
      ..writeAsStringSync('mY1lN0CCtv6wOTNENo17eFRi3kfvN9do/iyQudobErPiHJ77lwJbAfUzQ2dBQXeS4ufz29D2+ZxT7/ZRrV9RBQ==\n');
    final resReal = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', dummyTar.path, realManifest.path, realSig.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
      },
    );
    expect(resReal.exitCode, isNot(0));
    expect('${resReal.stderr}', isNot(contains('assinatura Ed25519')));
    expect('${resReal.stderr}', contains('linux-x64'));
  });

  test('2b: update-app recusa downgrade com AB ligado, aceita downgrade sem AB e faz upgrade atômico', () {
    final keys = generateTestKeypair();
    final env = setupGuardEnv(name: 'downgrade', installedVersion: '1.3.0', antiCheatMode: 'CHALLENGE', marker: 'root-v1.3.0');

    final downgradeRel = makeSignedRelease(
      dirPath: '${tmp.path}/rel_1_2_0',
      version: '1.2.0',
      marker: 'signed-v1.2.0',
      privPem: keys.privPem,
    );

    // 1. Downgrade with AB ON -> refused, old bundle intact.
    final resDownAb = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', downgradeRel.tarball.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
      },
    );
    expect(resDownAb.exitCode, isNot(0));
    expect('${resDownAb.stderr}', contains('downgrade'));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));

    // 2. Upgrade with AB ON -> accepted, atomic swap + perms.
    final upgradeRel = makeSignedRelease(
      dirPath: '${tmp.path}/rel_1_4_0',
      version: '1.4.0',
      marker: 'signed-v1.4.0',
      privPem: keys.privPem,
    );
    final resUpAb = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', upgradeRel.tarball.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
      },
    );
    expect(resUpAb.exitCode, 0, reason: 'stderr: ${resUpAb.stderr}');
    expect(env.bundleApp.readAsStringSync(), contains('signed-v1.4.0'));
    expect(Directory('${env.dest.path}/usr/local/lib/chronos/bundle.new').existsSync(), isFalse);
    expect(Directory('${env.dest.path}/usr/local/lib/chronos/bundle.old').existsSync(), isFalse);
    final appMode = (Process.runSync('stat', ['-c', '%a', env.bundleApp.path]).stdout as String).trim();
    expect(appMode, '755');

    // 3. Downgrade with AB OFF -> accepted (rollback legítimo sem AB).
    setAntiCheat(env.vaultState, env.db, 'OFF');
    final resDownNoAb = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', downgradeRel.tarball.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
      },
    );
    expect(resDownNoAb.exitCode, 0, reason: 'stderr: ${resDownNoAb.stderr}');
    expect(env.bundleApp.readAsStringSync(), contains('signed-v1.2.0'));
  });

  test('2b: update-app com tarball corrompido, SHA divergente ou incompleto mantém bundle antigo intacto', () {
    final keys = generateTestKeypair();
    final env = setupGuardEnv(name: 'corrupt', installedVersion: '1.3.0', antiCheatMode: 'CHALLENGE', marker: 'root-v1.3.0');

    // 1. SHA-256 mismatch
    final tampered = makeSignedRelease(
      dirPath: '${tmp.path}/tampered',
      version: '1.4.0',
      marker: 'evil',
      privPem: keys.privPem,
      corruptTarballAfterSign: true,
    );
    final resTamper = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', tampered.tarball.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
      },
    );
    expect(resTamper.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));

    // 2. Garbage tar.gz (even with matching SHA-256 in manifest)
    final garbage = makeSignedRelease(
      dirPath: '${tmp.path}/garbage',
      version: '1.4.0',
      marker: 'garbage',
      privPem: keys.privPem,
      garbageTarballBeforeSign: true,
    );
    final resGarbage = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', garbage.tarball.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
      },
    );
    expect(resGarbage.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));

    // 3. Incomplete bundle (missing chronos_proxy)
    final incomplete = makeSignedRelease(
      dirPath: '${tmp.path}/incomplete',
      version: '1.4.0',
      marker: 'incomplete',
      privPem: keys.privPem,
      complete: false,
    );
    final resIncomplete = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', incomplete.tarball.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
      },
    );
    expect(resIncomplete.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));
  });

  // ---- REVISÃO 1: TOCTOU — root só usa cópias em diretório root-only ----

  List<String> leftoverWork(Directory dest) {
    final lib = Directory('${dest.path}/usr/local/lib/chronos');
    if (!lib.existsSync()) return [];
    return lib
        .listSync()
        .map((e) => e.path.split('/').last)
        .where((n) => n.startsWith('.update-work') || n.startsWith('.bundle-extract'))
        .toList();
  }

  test('2b rev1(a): update-app usa só cópias em work (texto do script, sem reler caminhos do usuário)', () {
    final src = File('system/guard/chronos-guard').readAsStringSync();
    final start = src.indexOf('verify_signed_tarball_and_version() {');
    final end = src.indexOf('cmd_update_app() {');
    expect(start, greaterThan(0));
    expect(end, greaterThan(start));
    final body = src.substring(start, end);
    // Nenhuma leitura/extração do caminho original do usuário.
    expect(body, isNot(contains('tar -xzf "\$tarball"')));
    expect(body, isNot(contains('-in "\$manifest_path"')));
    expect(body, isNot(contains('"\$sig_path"')));
    expect(body, isNot(contains('"\$manifest_path"')),
        reason: 'assinatura/manifesto devem ser lidos da cópia');
    // Cópias feitas uma vez, recusando symlink/não-regular, em diretório root-only.
    expect(body, contains('safe_copy_regular'));
    expect(body, contains('mktemp -d'));
    expect(body, contains('trap '));
    expect(body, contains('tar -xzf "\$UPDATE_WORK/tarball.tar.gz"'));
    expect(body, contains('-in "\$UPDATE_WORK/manifest.json"'));
    expect(body, contains('chmod 0700'));
    expect(src, contains('safe_copy_regular() {'));
    expect(src, contains('O_NOFOLLOW'));
    expect(src, contains('MAX_TARBALL_BYTES=\$((512 * 1024 * 1024))'));
  });

  test('2b rev1(b): symlink no lugar do tarball (ou do manifesto/assinatura) → recusa e mantém bundle', () {
    final keys = generateTestKeypair();
    final env = setupGuardEnv(name: 'symlink', antiCheatMode: 'CHALLENGE', marker: 'root-v1.3.0');
    final rel = makeSignedRelease(
      dirPath: '${tmp.path}/rel_symlink',
      version: '1.4.0',
      marker: 'signed-v1.4.0',
      privPem: keys.privPem,
    );
    ProcessResult run(String tar, String manifest, String sig) => Process.runSync(
          'bash',
          ['system/guard/chronos-guard', 'update-app', tar, manifest, sig],
          environment: {
            ...Platform.environment,
            'CHRONOS_GUARD_ROOT': env.dest.path,
            'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
          },
        );

    final linkTar = Link('${tmp.path}/rel_symlink/chronos-linux-x64-link.tar.gz')..createSync(rel.tarball.path);
    final r1 = run(linkTar.path, rel.manifest.path, rel.sig.path);
    expect(r1.exitCode, isNot(0), reason: 'symlink como tarball deve ser recusado');
    expect('${r1.stderr}', contains('link simbólico'));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));

    final linkManifest = Link('${tmp.path}/rel_symlink/manifest-link.json')..createSync(rel.manifest.path);
    final r2 = run(rel.tarball.path, linkManifest.path, rel.sig.path);
    expect(r2.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));

    final linkSig = Link('${tmp.path}/rel_symlink/sig-link.sig')..createSync(rel.sig.path);
    final r3 = run(rel.tarball.path, rel.manifest.path, linkSig.path);
    expect(r3.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));

    // Não-regular (diretório / FIFO) também recusado.
    final notRegular = Directory('${tmp.path}/rel_symlink/dir.tar.gz')..createSync();
    final r4 = run(notRegular.path, rel.manifest.path, rel.sig.path);
    expect(r4.exitCode, isNot(0));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));
    expect(leftoverWork(env.dest), isEmpty);

    // Sanidade: o mesmo release sem symlink instala.
    final ok = run(rel.tarball.path, rel.manifest.path, rel.sig.path);
    expect(ok.exitCode, 0, reason: '${ok.stderr}');
    expect(env.bundleApp.readAsStringSync(), contains('signed-v1.4.0'));
    expect(leftoverWork(env.dest), isEmpty);
  });

  test('2b rev1(c): tarball trocado DEPOIS da cópia → instala o verificado, não o novo', () {
    final keys = generateTestKeypair();
    final env = setupGuardEnv(name: 'toctou', antiCheatMode: 'CHALLENGE', marker: 'root-v1.3.0');
    final rel = makeSignedRelease(
      dirPath: '${tmp.path}/rel_toctou',
      version: '1.4.0',
      marker: 'signed-v1.4.0',
      privPem: keys.privPem,
    );
    // Pacote "evil": tarball válido de outro conteúdo, que o usuário põe no lugar após a cópia.
    final evil = makeSignedRelease(
      dirPath: '${tmp.path}/rel_evil',
      version: '1.4.0',
      marker: 'EVIL-unsigned',
      privPem: keys.privPem,
    );
    final marker = File('${tmp.path}/hook_ran');
    final res = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', rel.tarball.path, rel.manifest.path, rel.sig.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
        'CHRONOS_TEST_AFTER_COPY_CMD':
            'cp -f "${evil.tarball.path}" "${rel.tarball.path}"; cp -f "${evil.manifest.path}" "${rel.manifest.path}"; touch "${marker.path}"',
      },
    );
    expect(marker.existsSync(), isTrue, reason: 'o gancho de troca pós-cópia precisa ter rodado');
    expect(res.exitCode, 0, reason: 'stderr: ${res.stderr}');
    expect(env.bundleApp.readAsStringSync(), contains('signed-v1.4.0'));
    expect(env.bundleApp.readAsStringSync(), isNot(contains('EVIL')));
    expect(leftoverWork(env.dest), isEmpty);
  });

  test('2b rev1(d): tarball acima do limite → recusa sem extrair e sem sobras', () {
    final keys = generateTestKeypair();
    final env = setupGuardEnv(name: 'limit', antiCheatMode: 'CHALLENGE', marker: 'root-v1.3.0');
    final rel = makeSignedRelease(
      dirPath: '${tmp.path}/rel_limit',
      version: '1.4.0',
      marker: 'signed-v1.4.0',
      privPem: keys.privPem,
    );
    expect(rel.tarball.lengthSync(), greaterThan(100));
    final res = Process.runSync(
      'bash',
      ['system/guard/chronos-guard', 'update-app', rel.tarball.path, rel.manifest.path, rel.sig.path],
      environment: {
        ...Platform.environment,
        'CHRONOS_GUARD_ROOT': env.dest.path,
        'CHRONOS_TEST_UPDATE_PUBKEY_B64': keys.pubB64,
        'CHRONOS_TEST_MAX_TARBALL_BYTES': '100',
      },
    );
    expect(res.exitCode, isNot(0));
    expect('${res.stderr}', contains('limite'));
    expect(env.bundleApp.readAsStringSync(), contains('root-v1.3.0'));
    expect(leftoverWork(env.dest), isEmpty);
  });

  test('2b: UpdateService.downloadAndInstall com Guard chama pkexec update-app e retorna bundle/chronos_app', () async {
    final gh = _FakeGithub();
    await gh.start();
    addTearDown(() => gh.server.close(force: true));

    final keys = generateTestKeypair();
    final rel = makeSignedRelease(
      dirPath: '${tmp.path}/gh_rel',
      version: '1.4.0',
      marker: 'v1.4.0',
      privPem: keys.privPem,
    );
    final archiveBytes = rel.tarball.readAsBytesSync();
    final manifestBytes = rel.manifest.readAsBytesSync();
    final sigText = rel.sig.readAsStringSync();
    final archiveSha = sha256OfFile(rel.tarball.path);

    final archiveName = 'chronos-linux-x64-1.4.0.tar.gz';
    gh.files['/dl/$archiveName'] = archiveBytes;
    gh.files['/dl/latest.json'] = manifestBytes;
    gh.files['/dl/latest.json.sig'] = utf8.encode(sigText);
    gh.publish(tag: 'v1.4.0', archiveName: archiveName);

    final calls = <({String exe, List<String> args, bool hadManifest, bool hadSig})>[];
    UpdateService buildSvc({required int pkexecExitCode}) => UpdateService(
          apiBase: gh.base,
          repository: 'o/r',
          currentVersionOverride: '1.3.0',
          installRootOverride: '${tmp.path}/app',
          guardBinaryPath: '/usr/local/lib/chronos/chronos-guard',
          guardInstalledOverride: true,
          isDevOverride: false,
          comparer: (a, b) => a.compareTo(b),
          hasher: (_) async => archiveSha,
          verifier: (bytes, sig) async {
            final m = jsonDecode(utf8.decode(bytes)) as Map<String, dynamic>;
            final a = (m['assets'] as Map)['linux-x64'] as Map;
            return ReleaseManifestDto(
              version: m['version'] as String,
              publishedAt: '',
              notes: m['notes'] as String? ?? '',
              guardSha256: '',
              assets: [
                ReleaseAssetDto(
                  platform: 'linux-x64',
                  name: a['name'] as String,
                  sha256: a['sha256'] as String,
                  size: a['size'] as int,
                ),
              ],
            );
          },
          pkexecRunner: (exe, args) async {
            final tarballPath = args.last;
            final dir = File(tarballPath).parent.path;
            calls.add((
              exe: exe,
              args: args,
              hadManifest: File('$dir/latest.json').existsSync(),
              hadSig: File('$dir/latest.json.sig').existsSync(),
            ));
            return ProcessResult(0, pkexecExitCode, '', pkexecExitCode == 0 ? '' : 'downgrade recusado');
          },
        );

    final svcOk = buildSvc(pkexecExitCode: 0);
    final info = await svcOk.checkForUpdate();
    expect(info, isNotNull);
    final exe = await svcOk.downloadAndInstall(info!, (_, _) {});
    expect(exe, '$guardBundleRoot/chronos_app');
    expect(calls.length, 1);
    expect(calls.first.exe, 'pkexec');
    expect(calls.first.args.sublist(0, 2), ['/usr/local/lib/chronos/chronos-guard', 'update-app']);
    expect(calls.first.args[2], endsWith('/$archiveName'));
    expect(calls.first.hadManifest, isTrue);
    expect(calls.first.hadSig, isTrue);

    final svcFail = buildSvc(pkexecExitCode: 1);
    final infoFail = await svcFail.checkForUpdate();
    await expectLater(svcFail.downloadAndInstall(infoFail!, (_, _) {}), throwsA(isA<StateError>()));
  });
}
