import 'dart:convert';
import 'dart:io';
import 'dart:ui';

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/browser_extension_guard.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/services/extension_crx_core.dart';
import 'package:chronos_app/services/extension_packager.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:flutter_test/flutter_test.dart';

Future<({String pemPath, String extensionId, String publicKeyBase64})> _createTempRsaKey(
  Directory dir, {
  String name = 'test_key.pem',
}) async {
  final pemPath = '${dir.path}/$name';
  final res = await Process.run('openssl', [
    'genpkey',
    '-algorithm',
    'RSA',
    '-pkeyopt',
    'rsa_keygen_bits:2048',
    '-out',
    pemPath,
  ]);
  if (res.exitCode != 0) {
    throw StateError('openssl genpkey failed: ${res.stderr}');
  }
  final pubB64 = ExtensionPackager.extractPublicKeyBase64FromPem(
    File(pemPath).readAsStringSync(),
  );
  final id = ExtensionPackager.extensionIdFromPublicKey(pubB64);
  return (pemPath: pemPath, extensionId: id, publicKeyBase64: pubB64);
}

Future<void> _copyMinimalChromeSource(Directory rootDir, {String version = '1.1.0'}) async {
  final realRoot = ExtensionPackager.findProjectRoot()!;
  final dst = Directory('${rootDir.path}/chronos_extension');
  await dst.create(recursive: true);
  final manifest = jsonDecode(
    await File('$realRoot/chronos_extension/manifest.json').readAsString(),
  ) as Map<String, dynamic>;
  manifest['version'] = version;
  await File('${dst.path}/manifest.json').writeAsString(
    '${const JsonEncoder.withIndent('  ').convert(manifest)}\n',
    flush: true,
  );
  final bg = File('$realRoot/chronos_extension/background.js');
  if (bg.existsSync()) {
    await bg.copy('${dst.path}/background.js');
  }
}

Future<void> _writePrebuiltCrx({
  required Directory rootDir,
  required String pemPath,
  required String version,
  String? outputPath,
}) async {
  final stageDir = await Directory.systemTemp.createTemp('chronos_prebuilt_stage_');
  try {
    final srcDir = Directory('${rootDir.path}/chronos_extension');
    for (final entity in srcDir.listSync(recursive: false)) {
      if (entity is File) {
        final name = entity.uri.pathSegments.last;
        await entity.copy('${stageDir.path}/$name');
      }
    }
    final pubB64 = ExtensionPackager.extractPublicKeyBase64FromPem(
      File(pemPath).readAsStringSync(),
    );
    final manFile = File('${stageDir.path}/manifest.json');
    final manifest = jsonDecode(await manFile.readAsString()) as Map<String, dynamic>;
    manifest['version'] = version;
    manifest['key'] = pubB64;
    manifest['update_url'] = ExtensionPackager.chromiumUpdateUrl;
    final bgFile = File('${stageDir.path}/background.js');
    if (bgFile.existsSync()) {
      final swName = 'sw_${version.replaceAll('.', '_')}.js';
      await bgFile.copy('${stageDir.path}/$swName');
      final bgMap = manifest['background'];
      if (bgMap is Map) {
        manifest['background'] = {
          ...Map<String, dynamic>.from(bgMap),
          'service_worker': swName,
        };
      }
    }
    await manFile.writeAsString('${const JsonEncoder.withIndent('  ').convert(manifest)}\n');

    final zipFile = File('${stageDir.path}/ext.zip');
    final zipRes = await Process.run('zip', ['-rq', '-X', zipFile.path, '.'], workingDirectory: stageDir.path);
    if (zipRes.exitCode != 0) {
      throw StateError('zip failed: ${zipRes.stderr}');
    }
    final crx = await ExtensionPackager.buildCrx3Bytes(
      zipBytes: await zipFile.readAsBytes(),
      pemPath: pemPath,
    );
    await File(outputPath ?? '${rootDir.path}/chronos_extension.crx').writeAsBytes(
      crx.crxBytes,
      flush: true,
    );
  } finally {
    await stageDir.delete(recursive: true);
  }
}

void main() {
  setUp(() {
    appLocale.value = const Locale('pt');
    ChronosGuardService.isWindowsOverride = false;
    BrowserExtensionGuard.resetForTest();
    BrowserExtensionInstaller.debugSetRepairStuckUntil(null);
    WebBlockServer.clearRegisteredChromeExtensionIdsForTest();
  });

  tearDown(() {
    ExtensionPackager.debugResetTestFixedKey();
    ChronosGuardService.isWindowsOverride = null;
    BrowserExtensionInstaller.debugSetRepairStuckUntil(null);
    WebBlockServer.clearRegisteredChromeExtensionIdsForTest();
  });

  test('L-REL-1: release usa CRX pré-assinado do bundle, ID fixo, sem gerar pem local', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel1_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle/data/chronos_assets')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath);
    await _copyMinimalChromeSource(root, version: '1.1.0');
    await _writePrebuiltCrx(rootDir: root, pemPath: key.pemPath, version: '1.3.1.7');

    final res = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      appVersionOverride: '1.3.1',
      forceRebuild: true,
    );

    expect(res.success, isTrue, reason: res.message);
    expect(res.extensionId, equals(key.extensionId));
    expect(res.version, equals('1.3.1.7'));
    expect(res.crxPath, isNotNull);
    expect(res.guardCrxPath, isNotNull);

    final expectedBytes = File('${root.path}/chronos_extension.crx').readAsBytesSync();
    expect(File(res.crxPath!).readAsBytesSync(), equals(expectedBytes));
    expect(File(res.guardCrxPath!).readAsBytesSync(), equals(expectedBytes));

    final dataDir = '${home.path}/.local/share/chronos';
    expect(File('$dataDir/chronos_extension.pem').existsSync(), isFalse);
    expect(File('$dataDir/${WebBlockServer.registeredExtensionIdsFileName}').existsSync(), isFalse);
    expect(File('$dataDir/guard/update.xml').readAsStringSync(), contains("appid='${key.extensionId}'"));
    expect(File('$dataDir/guard/update.xml').readAsStringSync(), contains("version='1.3.1.7'"));

    await Directory('${home.path}/.config/chromium/Default').create(recursive: true);
    final installReport = await BrowserExtensionInstaller.installAllAutomatically(
      homeOverride: home.path,
      projectRootOverride: root.path,
      appVersionOverride: '1.3.1',
      forceMandatory: true,
    );
    expect(installReport.success, isTrue, reason: installReport.message);
    final extJson = File(
      '${home.path}/.config/chromium/External Extensions/${key.extensionId}.json',
    );
    expect(extJson.existsSync(), isTrue);
    final extData = jsonDecode(extJson.readAsStringSync()) as Map<String, dynamic>;
    expect(extData['external_version'], equals('1.3.1.7'));
    expect(extData['external_crx'], equals('$dataDir/chronos_extension.crx'));
  });

  test('L-REL-2: release sem CRX pré-assinado falha claramente sem gerar chave aleatória', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel2_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath);
    await _copyMinimalChromeSource(root);

    final res = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      appVersionOverride: '1.3.1',
    );

    expect(res.success, isFalse);
    expect(res.crxPath, isNull);
    expect(res.guardCrxPath, isNull);
    final dataDir = '${home.path}/.local/share/chronos';
    expect(File('$dataDir/chronos_extension.pem').existsSync(), isFalse);
    expect(File('$dataDir/chronos_extension.crx').existsSync(), isFalse);
    expect(File('$dataDir/${WebBlockServer.registeredExtensionIdsFileName}').existsSync(), isFalse);
  });

  test('L-REL-3: release com CRX corrompido (lixo e ZIP adulterado) falha claramente sem chave local', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel3_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath);
    await _copyMinimalChromeSource(root);

    // 3a) lixo / truncado
    await File('${root.path}/chronos_extension.crx').writeAsBytes(utf8.encode('not-a-crx-at-all'));
    final resGarbage = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      appVersionOverride: '1.3.1',
    );
    expect(resGarbage.success, isFalse);
    expect(File('${home.path}/.local/share/chronos/chronos_extension.pem').existsSync(), isFalse);

    // 3b) CRX3 válido com byte adulterado no payload ZIP (assinatura inválida)
    await _writePrebuiltCrx(rootDir: root, pemPath: key.pemPath, version: '1.3.1.7');
    final bytes = File('${root.path}/chronos_extension.crx').readAsBytesSync();
    bytes[bytes.length - 10] ^= 0xff;
    await File('${root.path}/chronos_extension.crx').writeAsBytes(bytes, flush: true);

    final resTampered = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      appVersionOverride: '1.3.1',
    );
    expect(resTampered.success, isFalse);
    expect(File('${home.path}/.local/share/chronos/chronos_extension.pem').existsSync(), isFalse);
  });

  test('L-REL-4: release com CRX assinado com ID errado falha claramente', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel4_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);

    final expectedKey = await _createTempRsaKey(keysDir, name: 'expected.pem');
    final wrongKey = await _createTempRsaKey(keysDir, name: 'wrong.pem');
    ExtensionPackager.debugSetTestFixedKeyFromPem(expectedKey.pemPath);
    await _copyMinimalChromeSource(root);
    await _writePrebuiltCrx(rootDir: root, pemPath: wrongKey.pemPath, version: '1.3.1.7');

    final res = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      appVersionOverride: '1.3.1',
    );

    expect(res.success, isFalse);
    expect(res.message, contains(wrongKey.extensionId));
    expect(File('${home.path}/.local/share/chronos/chronos_extension.pem').existsSync(), isFalse);
  });

  test('L-REL-5: sem CRX válido no release, verifyAndAutoRepairExtensions entra em backoff e não entra em laço', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel5_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);
    await Directory('${home.path}/.config/chromium/Default').create(recursive: true);

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath);
    await _copyMinimalChromeSource(root);

    await BrowserExtensionInstaller.verifyAndAutoRepairExtensions(
      hasActiveSiteRules: true,
      isAntiCheatActive: true,
      homeOverride: home.path,
      projectRootOverride: root.path,
      appVersionOverride: '1.3.1',
    );

    expect(BrowserExtensionInstaller.debugRepairStuckUntil, isNotNull);
    final extDir = Directory('${home.path}/.config/chromium/External Extensions');
    expect(extDir.existsSync() ? extDir.listSync() : const [], isEmpty);
    expect(File('${home.path}/.local/share/chronos/chronos_extension.pem').existsSync(), isFalse);
    expect(
      BrowserExtensionInstaller.shouldAttemptAutoRepair(
        needsRepair: true,
        stuckUntil: BrowserExtensionInstaller.debugRepairStuckUntil,
        now: DateTime.now().add(const Duration(seconds: 15)),
      ),
      isFalse,
    );
  });

  test('L-REL-6: CRX pré-assinado é a fonte da verdade da versão no release', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel6_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath);
    await _copyMinimalChromeSource(root, version: '1.1.0');
    await _writePrebuiltCrx(rootDir: root, pemPath: key.pemPath, version: '1.3.1.9');

    final res = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      appVersionOverride: '1.3.1',
    );

    expect(res.success, isTrue, reason: res.message);
    expect(res.version, equals('1.3.1.9'));
    expect(
      BrowserExtensionInstaller.getExpectedExtensionVersion(
        homeOverride: home.path,
        projectRootOverride: root.path,
        guardConfPathOverride: '${tmp.path}/missing_guard.conf',
      ),
      equals('1.3.1.9'),
    );
  });

  test('L-REL-7: release mais antigo não rebaixa instalação mais nova já existente', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel7_');
    addTearDown(() => tmp.delete(recursive: true));
    final rootNew = Directory('${tmp.path}/bundle_new')..createSync(recursive: true);
    final rootOld = Directory('${tmp.path}/bundle_old')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath);
    await _copyMinimalChromeSource(rootNew, version: '1.1.0');
    await _writePrebuiltCrx(rootDir: rootNew, pemPath: key.pemPath, version: '1.4.0.1');
    await _copyMinimalChromeSource(rootOld, version: '1.1.0');
    await _writePrebuiltCrx(rootDir: rootOld, pemPath: key.pemPath, version: '1.3.0.1');

    final first = await ExtensionPackager.packageAll(
      projectRootOverride: rootNew.path,
      homeDirOverride: home.path,
      appVersionOverride: '1.4.0',
    );
    expect(first.success, isTrue, reason: first.message);
    expect(first.version, equals('1.4.0.1'));
    final newerBytes = File(first.crxPath!).readAsBytesSync();

    final older = await ExtensionPackager.packageAll(
      projectRootOverride: rootOld.path,
      homeDirOverride: home.path,
      appVersionOverride: '1.3.0',
      forceRebuild: true,
    );
    expect(older.success, isTrue, reason: older.message);
    expect(older.version, equals('1.4.0.1'));
    expect(File(older.crxPath!).readAsBytesSync(), equals(newerBytes));
    expect(File(older.guardCrxPath!).readAsBytesSync(), equals(newerBytes));
  });

  test('L-REL-8: chamadas repetidas no release são idempotentes (sem bump de versão)', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel8_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath);
    await _copyMinimalChromeSource(root, version: '1.1.0');
    await _writePrebuiltCrx(rootDir: root, pemPath: key.pemPath, version: '1.3.1.7');

    for (final force in [false, true, false]) {
      final res = await ExtensionPackager.packageAll(
        projectRootOverride: root.path,
        homeDirOverride: home.path,
        appVersionOverride: '1.3.1',
        forceRebuild: force,
      );
      expect(res.success, isTrue, reason: res.message);
      expect(res.version, equals('1.3.1.7'));
      expect(res.extensionId, equals(key.extensionId));
    }
  });

  test('L-REL-9: migração de instalação antiga remove pem local, External Extensions aleatório e registered_chrome_extension_ids.json', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel9_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);

    final fixedKey = await _createTempRsaKey(keysDir, name: 'fixed.pem');
    final oldKey = await _createTempRsaKey(keysDir, name: 'old_local.pem');
    await _copyMinimalChromeSource(root, version: '1.1.0');

    // Simula máquina antiga sem pem no root e com chave aleatória local + JSONs antigos
    final dataDir = Directory('${home.path}/.local/share/chronos')..createSync(recursive: true);
    await File(oldKey.pemPath).copy('${dataDir.path}/chronos_extension.pem');
    await _writePrebuiltCrx(
      rootDir: root,
      pemPath: oldKey.pemPath,
      version: '1.3.1.6',
      outputPath: '${dataDir.path}/chronos_extension.crx',
    );
    await Directory('${dataDir.path}/guard/build').create(recursive: true);
    await File('${dataDir.path}/chronos_extension.crx')
        .copy('${dataDir.path}/guard/build/chronos.crx');
    WebBlockServer.registerChromeExtensionId(oldKey.extensionId, dataDirOverride: dataDir.path);
    await File('${dataDir.path}/.ext_build_meta.json').writeAsString(
      jsonEncode({
        'version': '1.3.1.6',
        'appVersion': '1.3.1-rc.1',
        'extensionId': oldKey.extensionId,
      }),
    );

    final chromeExtDir = Directory('${home.path}/.config/google-chrome/External Extensions')
      ..createSync(recursive: true);
    final oldDesc = File('${chromeExtDir.path}/${oldKey.extensionId}.json');
    await oldDesc.writeAsString(
      jsonEncode({
        'external_crx': '${dataDir.path}/chronos_extension.crx',
        'external_version': '1.3.1.6',
      }),
    );

    // Agora chega o release novo com CRX pré-assinado pela chave fixa
    ExtensionPackager.debugSetTestFixedKeyFromPem(fixedKey.pemPath);
    await _writePrebuiltCrx(rootDir: root, pemPath: fixedKey.pemPath, version: '1.3.1.7');

    final report = await BrowserExtensionInstaller.installAllAutomatically(
      homeOverride: home.path,
      projectRootOverride: root.path,
      appVersionOverride: '1.3.1',
      forceMandatory: true,
    );
    expect(report.success, isTrue, reason: report.message);

    expect(File('${dataDir.path}/chronos_extension.pem').existsSync(), isFalse);
    final regFile = File('${dataDir.path}/${WebBlockServer.registeredExtensionIdsFileName}');
    expect(regFile.existsSync(), isFalse);
    expect(oldDesc.existsSync(), isFalse);
    expect(File('${chromeExtDir.path}/${fixedKey.extensionId}.json').existsSync(), isTrue);

    final prebuiltBytes = File('${root.path}/chronos_extension.crx').readAsBytesSync();
    expect(File('${dataDir.path}/chronos_extension.crx').readAsBytesSync(), equals(prebuiltBytes));
    expect(File('${dataDir.path}/guard/build/chronos.crx').readAsBytesSync(), equals(prebuiltBytes));

    // Garante que o servidor local rejeita o ID aleatório antigo (403) e aceita o fixo (204 CORS)
    addTearDown(WebBlockServer.stop);
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final client = HttpClient();
    addTearDown(client.close);
    Future<({int status, String? allowOrigin})> corsForOrigin(String extId) async {
      final req = await client.openUrl(
        'OPTIONS',
        Uri.parse('http://127.0.0.1:${WebBlockServer.port}/api/status'),
      );
      req.headers.set('Origin', 'chrome-extension://$extId');
      final resp = await req.close();
      await resp.drain<void>();
      return (
        status: resp.statusCode,
        allowOrigin: resp.headers.value('access-control-allow-origin'),
      );
    }
    final oldCors = await corsForOrigin(oldKey.extensionId);
    expect(oldCors.status, equals(HttpStatus.forbidden));
    expect(oldCors.allowOrigin, isNull);
    final fixedCors = await corsForOrigin(fixedKey.extensionId);
    expect(fixedCors.status, equals(HttpStatus.noContent));
    expect(fixedCors.allowOrigin, equals('chrome-extension://${fixedKey.extensionId}'));
  });

  test('L-DEV-1: modo dev (-dev) sem CRX pré-assinado segue como hoje', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_ldev1_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/repo')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    await _copyMinimalChromeSource(root, version: '1.1.0');

    final res = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      appVersionOverride: '0.0.0-dev',
    );
    expect(res.success, isTrue, reason: res.message);
    expect(res.extensionId, matches(RegExp(r'^[a-p]{32}$')));
    expect(File('${home.path}/.local/share/chronos/chronos_extension.pem').existsSync(), isTrue);
  });

  test('W-REG-1: Windows (isWindowsOverride: true) em release segue sem CRX, pasta descompactada e ID fixo', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_wreg1_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/bundle')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    await _copyMinimalChromeSource(root, version: '1.1.0');

    final res = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      localAppDataOverride: '${home.path}/AppData/Local',
      isWindowsOverride: true,
      appVersionOverride: '1.3.1',
    );
    expect(res.success, isTrue, reason: res.message);
    expect(res.crxPath, isNull);
    expect(res.extensionId, equals(ExtensionPackager.defaultChromeExtensionId));
    final manFile = File('${home.path}/AppData/Local/chronos/extension/manifest.json');
    expect(manFile.existsSync(), isTrue);
    final man = jsonDecode(manFile.readAsStringSync()) as Map<String, dynamic>;
    expect(
      ExtensionPackager.extensionIdFromPublicKey(man['key'] as String),
      equals(ExtensionPackager.defaultChromeExtensionId),
    );
  });

  test('L-REL-10: release com bundle novo de versão maior substitui CRX (usuário+Guard) e External Extensions/<fixo>.json', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_lrel10_');
    addTearDown(() => tmp.delete(recursive: true));
    final root1 = Directory('${tmp.path}/bundle_rc1')..createSync(recursive: true);
    final root2 = Directory('${tmp.path}/bundle_final')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);
    await Directory('${home.path}/.config/chromium/Default').create(recursive: true);

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath);

    await _copyMinimalChromeSource(root1, version: '1.1.0');
    await _writePrebuiltCrx(rootDir: root1, pemPath: key.pemPath, version: '1.3.0.701');
    final r1 = await BrowserExtensionInstaller.installAllAutomatically(
      homeOverride: home.path,
      projectRootOverride: root1.path,
      appVersionOverride: '1.3.0-rc.1',
      forceMandatory: true,
    );
    expect(r1.success, isTrue, reason: r1.message);

    final dataDir = '${home.path}/.local/share/chronos';
    final extJson = File(
      '${home.path}/.config/chromium/External Extensions/${key.extensionId}.json',
    );
    expect((jsonDecode(extJson.readAsStringSync()) as Map)['external_version'], equals('1.3.0.701'));

    await _copyMinimalChromeSource(root2, version: '1.1.0');
    await _writePrebuiltCrx(rootDir: root2, pemPath: key.pemPath, version: '1.3.0.799');
    final r2 = await BrowserExtensionInstaller.installAllAutomatically(
      homeOverride: home.path,
      projectRootOverride: root2.path,
      appVersionOverride: '1.3.0',
      forceMandatory: true,
    );
    expect(r2.success, isTrue, reason: r2.message);

    final crx2Bytes = File('${root2.path}/chronos_extension.crx').readAsBytesSync();
    expect(File('$dataDir/chronos_extension.crx').readAsBytesSync(), equals(crx2Bytes));
    expect(File('$dataDir/guard/build/chronos.crx').readAsBytesSync(), equals(crx2Bytes));
    expect(File('$dataDir/guard/update.xml').readAsStringSync(), contains("version='1.3.0.799'"));
    expect((jsonDecode(extJson.readAsStringSync()) as Map)['external_version'], equals('1.3.0.799'));
  });

  test('L-DEV-2: modo dev (-dev) COM chronos_extension.pem válida na raiz assina local com ID fixo', () async {
    final tmp = await Directory.systemTemp.createTemp('chronos_ldev2_');
    addTearDown(() => tmp.delete(recursive: true));
    final root = Directory('${tmp.path}/repo')..createSync(recursive: true);
    final home = Directory('${tmp.path}/home')..createSync(recursive: true);
    final keysDir = Directory('${tmp.path}/keys')..createSync(recursive: true);
    await _copyMinimalChromeSource(root, version: '1.1.0');

    final key = await _createTempRsaKey(keysDir);
    ExtensionPackager.debugSetTestFixedKeyFromPem(key.pemPath, providePemPath: false);
    await File(key.pemPath).copy('${root.path}/chronos_extension.pem');

    final res = await ExtensionPackager.packageAll(
      projectRootOverride: root.path,
      homeDirOverride: home.path,
      appVersionOverride: '0.0.0-dev',
    );
    expect(res.success, isTrue, reason: res.message);
    expect(res.extensionId, equals(key.extensionId));
    expect(res.crxPath, isNotNull);
    final check = await ExtensionCrxCore.inspectAndValidateCrx3(
      File(res.crxPath!).readAsBytesSync(),
      expectedExtensionId: key.extensionId,
    );
    expect(check.valid, isTrue, reason: check.error);
  });
}
