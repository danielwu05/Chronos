import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/update_service.dart';
import 'package:chronos_app/src/rust/api/updater.dart';
import 'package:flutter_test/flutter_test.dart';

/// Minimal fake GitHub: release list, /releases/latest (which, like GitHub, skips pre-releases) + asset downloads.
class _FakeGithub {
  late HttpServer server;
  Map<String, dynamic> release = {};

  /// Other releases of the repository, listed after [release].
  List<Object?> others = [];
  final List<String> requests = [];
  final Map<String, List<int>> files = {};

  String get base => 'http://127.0.0.1:${server.port}';

  Future<void> start() async {
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((req) async {
      final path = req.uri.path;
      requests.add(path);
      if (path == '/repos/o/r/releases') {
        req.response.headers.contentType = ContentType.json;
        req.response.write(jsonEncode([release, ...others]));
      } else if (path == '/repos/o/r/releases/latest') {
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

  void publish({required String tag, required List<String> packages, bool prerelease = false}) {
    release = {
      'tag_name': tag,
      'draft': false,
      'prerelease': prerelease,
      'body': 'notas',
      'assets': [
        for (final name in [...packages, 'latest.json', 'latest.json.sig'])
          {'name': name, 'browser_download_url': '$base/dl/$name'},
      ],
    };
  }
}

int _cmp(String a, String b) {
  List<int> k(String v) => v.split(RegExp(r'[-+]')).first.split('.').map((e) => int.tryParse(e) ?? 0).toList();
  int? rc(String v) {
    final m = RegExp(r'-rc\.(\d+)$').firstMatch(v.trim());
    return m != null ? int.tryParse(m[1]!) : null;
  }
  final x = k(a), y = k(b);
  for (var i = 0; i < 3; i++) {
    final d = (i < x.length ? x[i] : 0) - (i < y.length ? y[i] : 0);
    if (d != 0) return d.sign;
  }
  final ra = rc(a), rb = rc(b);
  if (ra == null && rb == null) return 0;
  if (ra == null) return 1;
  if (rb == null) return -1;
  return ra.compareTo(rb).sign;
}

void main() {
  late Directory tmp;
  late _FakeGithub gh;

  setUp(() async {
    tmp = await Directory.systemTemp.createTemp('chronos_update_test_');
    gh = _FakeGithub();
    await gh.start();
  });

  tearDown(() async {
    await gh.server.close(force: true);
    if (tmp.existsSync()) tmp.deleteSync(recursive: true);
  });

  /// Builds a release tar.gz shaped like the Flutter bundle.
  Future<List<int>> buildArchive({bool complete = true}) async {
    final bundle = Directory('${tmp.path}/bundle_src')..createSync(recursive: true);
    File('${bundle.path}/chronos_app').writeAsStringSync('#!/bin/sh\n');
    if (complete) File('${bundle.path}/chronos_proxy').writeAsStringSync('bin');
    File('${bundle.path}/data/chronos_assets/chronos_extension/manifest.json')
      ..createSync(recursive: true)
      ..writeAsStringSync('{}');
    final out = '${tmp.path}/pkg.tar.gz';
    final r = await Process.run('tar', ['-czf', out, '-C', bundle.path, '.']);
    expect(r.exitCode, 0, reason: '${r.stderr}');
    bundle.deleteSync(recursive: true);
    return File(out).readAsBytesSync();
  }

  UpdateService makeService({
    required String sha,
    String current = '1.0.0',
    bool signatureValid = true,
    String manifestVersion = '1.1.0',
    String os = 'linux',
    WindowsInstaller? windowsInstaller,
    ApkInstaller? apkInstaller,
  }) {
    return UpdateService(
      windowsInstaller: windowsInstaller,
      apkInstaller: apkInstaller,
      downloadRootOverride: '${tmp.path}/dl',
      apiBase: gh.base,
      repository: 'o/r',
      currentVersionOverride: current,
      installRootOverride: '${tmp.path}/app',
      guardBinaryPath: '${tmp.path}/no-guard',
      osOverride: os,
      comparer: _cmp,
      hasher: (p) async => RegExp(r'\.(tar\.gz|exe|apk)$').hasMatch(p) ? sha : 'x',
      verifier: (bytes, sig) async {
        if (!signatureValid || sig != 'SIG') throw 'Assinatura da atualização inválida';
        final m = jsonDecode(utf8.decode(bytes)) as Map<String, dynamic>;
        return ReleaseManifestDto(
          version: m['version'] as String,
          publishedAt: '',
          notes: 'Novidades',
          guardSha256: '',
          assets: [
            for (final MapEntry(key: platform, value: a) in (m['assets'] as Map<String, dynamic>).entries)
              ReleaseAssetDto(platform: platform, name: a['name'] as String, sha256: a['sha256'] as String, size: a['size'] as int),
          ],
        );
      },
    )..toString();
  }

  void serveRelease(
    List<int> archive, {
    String version = '1.1.0',
    String sha = 'abc',
    bool prerelease = false,
    Set<String> platforms = const {'linux-x64'},
    bool apk = false,
  }) {
    final name = 'chronos-linux-x64-$version.tar.gz';
    gh.files['/dl/$name'] = archive;
    gh.files['/dl/Chronos-Setup-$version.exe'] = utf8.encode('MZsetup');
    gh.files['/dl/chronos-android-$version.apk'] = utf8.encode('PKapk..');
    gh.files['/dl/latest.json'] = utf8.encode(jsonEncode({
      'version': version,
      'assets': {
        if (platforms.contains('linux-x64')) 'linux-x64': {'name': name, 'sha256': sha, 'size': archive.length},
        if (platforms.contains('windows-x64'))
          'windows-x64': {'name': 'Chronos-Setup-$version.exe', 'sha256': 'f00d', 'size': 7},
        if (platforms.contains('android-apk'))
          'android-apk': {'name': 'chronos-android-$version.apk', 'sha256': 'f00d', 'size': 7},
      },
    }));
    gh.files['/dl/latest.json.sig'] = utf8.encode('SIG\n');
    gh.publish(
      tag: 'v$version',
      packages: [
        name,
        if (platforms.contains('windows-x64')) 'Chronos-Setup-$version.exe',
        if (apk || platforms.contains('android-apk')) 'chronos-android-$version.apk',
      ],
      prerelease: prerelease,
    );
  }

  test('detects a newer signed release and installs it atomically', () async {
    final archive = await buildArchive();
    serveRelease(archive);
    final service = makeService(sha: 'abc');

    final info = await service.checkForUpdate();
    expect(info, isNotNull);
    expect(info!.version, '1.1.0');
    expect(info.notes, 'Novidades');

    final stages = <UpdateStage>[];
    final exe = await service.downloadAndInstall(info, (s, _) => stages.add(s));
    expect(exe, '${tmp.path}/app/current/chronos_app');
    expect(Link('${tmp.path}/app/current').targetSync(), 'versions/1.1.0');
    expect(File('${tmp.path}/app/current/chronos_proxy').existsSync(), isTrue);
    expect(stages, containsAllInOrder([UpdateStage.downloading, UpdateStage.verifying, UpdateStage.installing]));
    expect(Directory('${tmp.path}/app/.download').listSync(), isEmpty);
  });

  // UPD-1: the package on offer must belong to the running platform.
  test('each platform reads its own manifest key', () {
    expect(UpdateService.platformKeyFor('linux'), 'linux-x64');
    expect(UpdateService.platformKeyFor('windows'), 'windows-x64');
    expect(UpdateService.platformKeyFor('android'), 'android-apk');
    for (final os in ['ios', 'macos', 'fuchsia', '']) {
      expect(UpdateService.platformKeyFor(os), isNull, reason: os);
    }
  });

  test('each platform is only told about its own package', () async {
    final archive = await buildArchive();
    for (final platforms in [{'linux-x64'}, {'linux-x64', 'windows-x64'}]) {
      serveRelease(archive, platforms: platforms);
      expect((await makeService(sha: 'abc').checkForUpdate())?.archiveName, 'chronos-linux-x64-1.1.0.tar.gz');
      final win = await makeService(sha: 'abc', os: 'windows').check();
      final has = platforms.contains('windows-x64');
      expect(win.info?.version, has ? '1.1.0' : null, reason: '$platforms');
      expect(win.info?.pageUrl, has ? 'https://github.com/o/r/releases/tag/v1.1.0' : null);
      expect(win.upToDate, isFalse, reason: 'there is a newer one, with or without a package');
      for (final os in ['android', 'macos', '']) {
        expect(await makeService(sha: 'abc', os: os).checkForUpdate(), isNull, reason: '$os $platforms');
      }
    }
    // A Windows-only manifest offers nothing to Linux either.
    serveRelease(archive, platforms: {'windows-x64'});
    expect(await makeService(sha: 'abc').checkForUpdate(), isNull);
  });

  const all = {'linux-x64', 'windows-x64', 'android-apk'};

  test('Windows downloads the Setup and hands it with the signed manifest to the service', () async {
    serveRelease(await buildArchive(), platforms: all);
    Directory('${tmp.path}/dl/chronos-update').createSync(recursive: true);
    File('${tmp.path}/dl/chronos-update/Chronos-Setup-1.0.5.exe').writeAsStringSync('old');
    final calls = <(String, String, String, String)>[];
    final service = makeService(
      sha: 'f00d',
      os: 'windows',
      windowsInstaller: (path, manifest, sig) async {
        calls.add((path, File(path).readAsStringSync(), manifest, sig));
        return (success: true, message: 'ok');
      },
    );
    final info = (await service.checkForUpdate())!;
    expect(info.canInstall, isTrue);
    final stages = <UpdateStage>[];
    expect(await service.downloadAndInstall(info, (s, _) => stages.add(s)), isNull, reason: 'the Setup restarts the app');
    final (path, content, manifest, sig) = calls.single;
    expect(path.replaceAll(r'\', '/'), '${tmp.path}/dl/chronos-update/Chronos-Setup-1.1.0.exe', reason: 'name checked by the service');
    expect(content, 'MZsetup');
    expect(manifest, utf8.decode(gh.files['/dl/latest.json']!), reason: 'exact signed bytes');
    expect(sig, 'SIG');
    expect(File('${tmp.path}/dl/chronos-update/Chronos-Setup-1.0.5.exe').existsSync(), isFalse, reason: 'old Setup removed');
    expect(stages.toSet().toList(), [UpdateStage.downloading, UpdateStage.verifying, UpdateStage.installing]);
    expect(Directory('${tmp.path}/app').existsSync(), isFalse);
  });

  test('a refusal of the service reaches the user', () async {
    serveRelease(await buildArchive(), platforms: all);
    final service = makeService(
      sha: 'f00d', os: 'windows', windowsInstaller: (_, _, _) async => (success: false, message: 'recusada'));
    final info = (await service.checkForUpdate())!;
    await expectLater(service.downloadAndInstall(info, (_, _) {}),
        throwsA(isA<StateError>().having((e) => e.message, 'message', 'recusada')));
  });

  test('Android downloads the APK and opens the system installer', () async {
    serveRelease(await buildArchive(), platforms: all);
    final opened = <String>[];
    var result = true;
    final service = makeService(
      sha: 'f00d',
      os: 'android',
      apkInstaller: (path) async {
        opened.add('$path ${File(path).readAsStringSync()}');
        return result;
      },
    );
    final info = (await service.checkForUpdate())!;
    expect(info.canInstall, isTrue);
    expect(await service.downloadAndInstall(info, (_, _) {}), isNull);
    expect(opened, ['${tmp.path}/dl/chronos-update/chronos-android-1.1.0.apk PKapk..']);
    result = false;
    await expectLater(service.downloadAndInstall(info, (_, _) {}), throwsStateError);
  });

  test('Windows and Android: a wrong hash or a failed download never reaches the installer', () async {
    serveRelease(await buildArchive(), platforms: all);
    for (final os in ['windows', 'android']) {
      var calls = 0;
      UpdateService service(String sha) => makeService(
            sha: sha,
            os: os,
            windowsInstaller: (_, _, _) async => (success: ++calls > 0, message: ''),
            apkInstaller: (_) async => ++calls > 0,
          );
      final info = (await service('f00d').checkForUpdate())!;
      await expectLater(service('other').downloadAndInstall(info, (_, _) {}), throwsStateError, reason: os);
      expect(Directory('${tmp.path}/dl/chronos-update').listSync(), isEmpty, reason: os);
      gh.files.remove('/dl/${info.archiveName}');
      await expectLater(service('f00d').downloadAndInstall(info, (_, _) {}), throwsA(isA<HttpException>()), reason: os);
      expect(calls, 0, reason: os);
    }
  });

  test('without a signed hash nothing is installed', () async {
    serveRelease(await buildArchive(), apk: true);
    final service = makeService(sha: '', os: 'android', apkInstaller: (_) async => fail('must not install'));
    await expectLater(
        service.downloadAndInstall((await service.checkForUpdate())!, (_, _) {}), throwsUnsupportedError);
  });

  test('only a signed manifest can say that Windows is up to date', () async {
    final archive = await buildArchive();
    const both = {'linux-x64', 'windows-x64'};
    Future<UpdateCheck> check({String current = '1.1.0', bool valid = true}) =>
        makeService(sha: 'abc', os: 'windows', current: current, signatureValid: valid).check();
    serveRelease(archive, platforms: both);
    expect(await check(), (info: null, upToDate: true));
    expect(await check(current: '1.2.0'), (info: null, upToDate: true));
    expect(await check(valid: false), (info: null, upToDate: false));
    expect(await check(current: '1.0.0', valid: false), (info: null, upToDate: false));
    serveRelease(archive, platforms: both, prerelease: true);
    expect(await check(), (info: null, upToDate: false));
    gh.release = {'message': 'API rate limit exceeded'};
    expect(await check(), (info: null, upToDate: false));
    // Setup listed in the manifest but missing from the release: nothing to download there.
    serveRelease(archive, platforms: both);
    gh.release['assets'] = [
      for (final a in gh.release['assets'] as List)
        if (!(a['name'] as String).endsWith('.exe')) a,
    ];
    expect(await check(current: '1.0.0'), (info: null, upToDate: false));
  });

  test('no update when same version, pre-release, or bad signature', () async {
    final archive = await buildArchive();
    serveRelease(archive);
    expect(await makeService(sha: 'abc', current: '1.1.0').checkForUpdate(), isNull);
    expect(await makeService(sha: 'abc', signatureValid: false).checkForUpdate(), isNull);
    serveRelease(archive, prerelease: true);
    expect(await makeService(sha: 'abc').checkForUpdate(), isNull);
  });

  test('rc device updates to final release and never downgrades', () async {
    final archive = await buildArchive();
    serveRelease(archive, version: '1.3.1');
    final up = await makeService(sha: 'abc', current: '1.3.1-rc.1').checkForUpdate();
    expect(up, isNotNull);
    expect(up!.version, '1.3.1');

    serveRelease(archive, version: '1.3.0');
    expect(await makeService(sha: 'abc', current: '1.3.1-rc.1').checkForUpdate(), isNull);
  });

  Map<String, dynamic> bare(String tag, {bool draft = false, bool prerelease = true}) =>
      {'tag_name': tag, 'draft': draft, 'prerelease': prerelease, 'body': '', 'assets': <Object>[]};

  test('UPD-RC: an rc device is told about a newer rc on every platform', () async {
    final archive = await buildArchive();
    serveRelease(archive, version: '1.3.1-rc.2', prerelease: true, platforms: {'linux-x64', 'windows-x64'}, apk: true);
    // Order of the list does not matter; drafts, junk and entries without a manifest are skipped.
    gh.others = [
      bare('v1.2.1', prerelease: false),
      bare('v9.0.0-rc.1', draft: true),
      bare('v1.4.0-rc.1'),
      bare('nightly'),
      null,
      'x',
    ];
    for (final os in ['linux', 'windows', 'android']) {
      final c = await makeService(sha: 'abc', current: '1.3.1-rc.1', os: os).check();
      expect(c.info?.version, '1.3.1-rc.2', reason: os);
      expect(c.info?.pageUrl, 'https://github.com/o/r/releases/tag/v1.3.1-rc.2');
      expect(await makeService(sha: 'abc', current: '1.3.1-rc.2', os: os).check(), (info: null, upToDate: true), reason: os);
      expect(await makeService(sha: 'abc', current: '1.3.1-rc.10', os: os).check(), (info: null, upToDate: true), reason: os);
      expect((await makeService(sha: 'abc', current: '1.3.1-rc.1', signatureValid: false, os: os).check()),
          (info: null, upToDate: false), reason: os);
    }
  });

  test('UPD-RC: with a final and an rc of the same version, the final wins', () async {
    serveRelease(await buildArchive(), version: '1.3.1');
    gh.others = [
      {...bare('v1.3.1-rc.3'), 'assets': gh.release['assets']},
    ];
    expect((await makeService(sha: 'abc', current: '1.3.1-rc.2').checkForUpdate())?.version, '1.3.1');
  });

  test('UPD-RC: a stable device only asks for the latest stable', () async {
    serveRelease(await buildArchive(), version: '1.4.0-rc.1', prerelease: true);
    expect(await makeService(sha: 'abc', current: '1.3.1').checkForUpdate(), isNull);
    expect(gh.requests, ['/repos/o/r/releases/latest']);
  });

  test('UPD-RC: empty list or an API error is not "up to date"', () async {
    gh.release = bare('v1.2.1', prerelease: false);
    expect(await makeService(sha: 'abc', current: '1.3.1-rc.1').check(), (info: null, upToDate: false));
    final offline = makeService(sha: 'abc', current: '1.3.1-rc.1');
    await gh.server.close(force: true);
    expect(await offline.check(), (info: null, upToDate: false));
  });

  test('Android is told about a release only when its APK was published', () async {
    final archive = await buildArchive();
    serveRelease(archive, apk: true);
    final info = (await makeService(sha: 'abc', os: 'android').checkForUpdate())!;
    expect(info.version, '1.1.0');
    expect(info.archiveName, 'chronos-android-1.1.0.apk');
    expect(info.canInstall, isFalse, reason: 'rc.2 and older do not sign the APK hash: only the page is offered');
    serveRelease(archive);
    expect(await makeService(sha: 'abc', os: 'android').check(), (info: null, upToDate: false));
  });

  test('sha mismatch or incomplete package never moves current', () async {
    final good = await buildArchive();
    serveRelease(good);
    final service = makeService(sha: 'abc');
    final info = (await service.checkForUpdate())!;
    await service.downloadAndInstall(info, (_, _) {});
    expect(Link('${tmp.path}/app/current').targetSync(), 'versions/1.1.0');

    // Wrong hash for 1.2.0
    serveRelease(good, version: '1.2.0', sha: 'expected');
    final svc2 = makeService(sha: 'actual-different', current: '1.1.0');
    final info2 = await svc2.checkForUpdate();
    expect(info2, isNotNull);
    await expectLater(svc2.downloadAndInstall(info2!, (_, _) {}), throwsA(isA<StateError>()));
    expect(Link('${tmp.path}/app/current').targetSync(), 'versions/1.1.0');

    // Incomplete archive (no chronos_proxy) for 1.3.0
    final broken = await buildArchive(complete: false);
    serveRelease(broken, version: '1.3.0', sha: 'abc');
    final svc3 = makeService(sha: 'abc', current: '1.1.0');
    final info3 = (await svc3.checkForUpdate())!;
    await expectLater(svc3.downloadAndInstall(info3, (_, _) {}), throwsA(isA<StateError>()));
    expect(Link('${tmp.path}/app/current').targetSync(), 'versions/1.1.0');
    expect(Directory('${tmp.path}/app/versions/1.3.0').existsSync(), isFalse);
  });

  test('keeps only the two newest versions', () async {
    for (final v in ['1.1.0', '1.2.0', '1.3.0']) {
      serveRelease(await buildArchive(), version: v);
      final svc = makeService(sha: 'abc', current: '1.0.0');
      await svc.downloadAndInstall((await svc.checkForUpdate())!, (_, _) {});
    }
    final names = Directory('${tmp.path}/app/versions')
        .listSync()
        .map((e) => e.uri.pathSegments.where((s) => s.isNotEmpty).last)
        .toSet();
    expect(names, {'1.2.0', '1.3.0'});
    expect(Link('${tmp.path}/app/current').targetSync(), 'versions/1.3.0');
  });
}
