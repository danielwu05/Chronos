import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/services/extension_crx_core.dart';
import 'package:chronos_app/services/extension_packager.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  tearDown(() {
    ChronosGuardService.isWindowsOverride = null;
    ChronosProfile.isDevOverride = null;
    WebBlockServer.clearRegisteredChromeExtensionIdsForTest();
  });

  group('SEC-1 Rodada 2 - ID deterministico em todas as instalacoes Chromium', () {
    test('Test 2: instalacao descompactada no Windows (Edge/Chrome/Brave) gera manifest com key e ID fixo', () async {
      final tmpHome = await Directory.systemTemp.createTemp('chronos_win_unpacked_');
      try {
        ChronosGuardService.isWindowsOverride = true;
        final report = await BrowserExtensionInstaller.installAllAutomatically(
          homeOverride: tmpHome.path,
        );
        expect(report.success, isTrue, reason: report.message);

        final canonicalDir = BrowserExtensionInstaller.getCanonicalExtensionDir(
          homeOverride: tmpHome.path,
          isWindowsOverride: true,
        );
        final chromeDir = BrowserExtensionInstaller.getChromeExtensionDir(
          homeOverride: tmpHome.path,
          isWindowsOverride: true,
        );
        expect(canonicalDir, contains('AppData'));
        expect(chromeDir, equals(canonicalDir));

        final manifestFile = File('$canonicalDir/manifest.json');
        expect(manifestFile.existsSync(), isTrue, reason: 'manifest.json deve existir em $canonicalDir');
        final manifest = jsonDecode(manifestFile.readAsStringSync()) as Map<String, dynamic>;
        expect(manifest['key'], isA<String>());
        expect((manifest['key'] as String).isNotEmpty, isTrue);
        expect(
          ExtensionPackager.extensionIdFromPublicKey(manifest['key'] as String),
          equals(ExtensionPackager.defaultChromeExtensionId),
        );

        // Mesmo no modo dev no Windows, getCanonicalExtensionDir/getChromeExtensionDir entrega pasta com key
        ChronosProfile.isDevOverride = true;
        final devDir = BrowserExtensionInstaller.getChromeExtensionDir(
          homeOverride: tmpHome.path,
          isWindowsOverride: true,
        );
        expect(devDir, equals(canonicalDir));

        // ZIP exportado para Downloads (carregamento manual) tambem leva key e nunca .pem
        final dlZip = await BrowserExtensionInstaller.exportExtensionZipToDownloads(
          homeOverride: tmpHome.path,
        );
        expect(dlZip, isNotNull);
        final dlList = await Process.run('unzip', ['-l', dlZip!]);
        expect(dlList.exitCode, equals(0));
        expect(dlList.stdout.toString(), isNot(contains('.pem')));
        final dlMan = jsonDecode(
          (await Process.run('unzip', ['-p', dlZip, 'manifest.json'])).stdout.toString(),
        ) as Map<String, dynamic>;
        expect(
          ExtensionPackager.extensionIdFromPublicKey(dlMan['key'] as String),
          equals(ExtensionPackager.defaultChromeExtensionId),
        );
      } finally {
        await tmpHome.delete(recursive: true);
      }
    });

    test('Test 3: Linux CRX e pasta descompactada mantem ID deterministico da chave fixa', () async {
      final tmpHome = await Directory.systemTemp.createTemp('chronos_linux_crx_');
      try {
        final testPem = File('${tmpHome.path}/test_fixed.pem');
        final gen = await Process.run('openssl', [
          'genpkey',
          '-algorithm',
          'RSA',
          '-pkeyopt',
          'rsa_keygen_bits:2048',
          '-out',
          testPem.path,
        ]);
        expect(gen.exitCode, equals(0), reason: '${gen.stderr}');
        ExtensionPackager.debugSetTestFixedKeyFromPem(testPem.path);
        final expectedId = ExtensionPackager.expectedChromeExtensionId;

        ChronosGuardService.isWindowsOverride = false;
        final res = await ExtensionPackager.packageAll(
          homeDirOverride: tmpHome.path,
          forceRebuild: true,
        );
        expect(res.success, isTrue, reason: res.message);
        expect(res.extensionId, equals(expectedId));
        expect(res.crxPath, isNotNull);
        expect(File(res.crxPath!).existsSync(), isTrue);

        final crxCheck = await ExtensionCrxCore.inspectAndValidateCrx3(
          File(res.crxPath!).readAsBytesSync(),
          expectedExtensionId: expectedId,
        );
        expect(crxCheck.valid, isTrue, reason: crxCheck.error);
        expect(crxCheck.extensionId, equals(expectedId));

        final unpackedManifest = jsonDecode(
          File('${tmpHome.path}/.local/share/chronos/extension/manifest.json').readAsStringSync(),
        ) as Map<String, dynamic>;
        expect(unpackedManifest['key'], isA<String>());
        expect(
          ExtensionPackager.extensionIdFromPublicKey(unpackedManifest['key'] as String),
          equals(expectedId),
        );
      } finally {
        ExtensionPackager.debugResetTestFixedKey();
        await tmpHome.delete(recursive: true);
      }
    });

    test('Test 4: zip de loja NAO contem key nem .pem', () async {
      final tmpDist = await Directory.systemTemp.createTemp('chronos_store_zip_');
      try {
        final store = await ExtensionPackager.packageStoreExtensions(
          distDirOverride: tmpDist.path,
        );
        expect(store.success, isTrue, reason: store.message);
        expect(store.chromeZipPath, isNotNull);
        expect(store.edgeZipPath, isNotNull);

        for (final zipPath in [store.chromeZipPath!, store.edgeZipPath!]) {
          final listRes = await Process.run('unzip', ['-l', zipPath]);
          expect(listRes.exitCode, equals(0));
          expect(listRes.stdout.toString(), isNot(contains('.pem')));

          final manRes = await Process.run('unzip', ['-p', zipPath, 'manifest.json']);
          expect(manRes.exitCode, equals(0));
          final manifest = jsonDecode(manRes.stdout.toString()) as Map<String, dynamic>;
          expect(manifest.containsKey('key'), isFalse);
          expect(manifest.containsKey('update_url'), isFalse);
        }
      } finally {
        await tmpDist.delete(recursive: true);
      }
    });

    test('Test 5: .pem ausente ou corrompido loga erro, nao quebra e usa chave publica embutida', () async {
      final tmpRoot = await Directory.systemTemp.createTemp('chronos_no_pem_root_');
      final tmpHome = await Directory.systemTemp.createTemp('chronos_no_pem_home_');
      try {
        await Directory('${tmpRoot.path}/chronos_extension').create(recursive: true);
        await File('chronos_extension/manifest.json')
            .copy('${tmpRoot.path}/chronos_extension/manifest.json');
        await File('chronos_extension/background.js')
            .copy('${tmpRoot.path}/chronos_extension/background.js');

        final logs = <String>[];
        // 5a) .pem ausente
        final resAbsent = await ExtensionPackager.prepareUnpackedExtension(
          projectRootOverride: tmpRoot.path,
          homeDirOverride: tmpHome.path,
          isWindowsOverride: true,
          logSink: logs.add,
        );
        expect(resAbsent.success, isTrue, reason: resAbsent.message);
        expect(resAbsent.extensionId, equals('jmbcpjljbgjabggbblfajojeahficjgi'));
        expect(logs.join('\n').toLowerCase(), contains('pem'));

        final manAbsent = jsonDecode(
          File('${resAbsent.unpackedDir}/manifest.json').readAsStringSync(),
        ) as Map<String, dynamic>;
        expect(manAbsent['key'], equals(ExtensionPackager.defaultChromeExtensionPublicKey));
        expect(manAbsent['key'].toString(), isNot(contains('PRIVATE KEY')));

        // 5b) .pem corrompido
        logs.clear();
        await File('${tmpRoot.path}/chronos_extension.pem').writeAsString('corrupted-not-a-pem');
        final resCorrupt = await ExtensionPackager.packageAll(
          projectRootOverride: tmpRoot.path,
          homeDirOverride: tmpHome.path,
          forceRebuild: true,
          logSink: logs.add,
        );
        expect(resCorrupt.success, isTrue, reason: resCorrupt.message);
        expect(logs.join('\n').toLowerCase(), contains('pem'));

        final manCorrupt = jsonDecode(
          File('${tmpHome.path}/.local/share/chronos/extension/manifest.json').readAsStringSync(),
        ) as Map<String, dynamic>;
        expect(manCorrupt['key'], equals(ExtensionPackager.defaultChromeExtensionPublicKey));

        // Quando CRX3 no Linux precisou gerar chave local (fallback sem .pem mestre),
        // o ID real do CRX3 fica registrado em registered_chrome_extension_ids.json.
        final regFile = File(
          '${tmpHome.path}/.local/share/chronos/${WebBlockServer.registeredExtensionIdsFileName}',
        );
        expect(regFile.existsSync(), isTrue);
        final regList = jsonDecode(regFile.readAsStringSync()) as List<dynamic>;
        expect(regList, contains(resCorrupt.extensionId));
      } finally {
        await tmpRoot.delete(recursive: true);
        await tmpHome.delete(recursive: true);
      }
    });

    test('Test 6: reinstalar sobre instalacao antiga sem key atualiza manifest e remove caminho antigo', () async {
      final tmpHome = await Directory.systemTemp.createTemp('chronos_reinstall_');
      try {
        ChronosGuardService.isWindowsOverride = true;

        // Simula instalacao antiga no caminho legado (.local/share) e no canonico sem key
        final legacyDir = Directory('${tmpHome.path}/.local/share/chronos/extension');
        await legacyDir.create(recursive: true);
        await File('${legacyDir.path}/manifest.json').writeAsString(
          jsonEncode({'manifest_version': 3, 'name': 'Chronos Old', 'version': '1.0.0'}),
        );

        final canonicalOld = Directory('${tmpHome.path}/AppData/Local/chronos/extension');
        await canonicalOld.create(recursive: true);
        await File('${canonicalOld.path}/manifest.json').writeAsString(
          jsonEncode({'manifest_version': 3, 'name': 'Chronos Old', 'version': '1.0.0'}),
        );
        await File('${canonicalOld.path}/stale_legacy_file.js').writeAsString('// old');

        final report = await BrowserExtensionInstaller.installAllAutomatically(
          homeOverride: tmpHome.path,
        );
        expect(report.success, isTrue, reason: report.message);

        // Caminho antigo removido (sem duas copias da extensao)
        expect(legacyDir.existsSync(), isFalse);
        expect(File('${canonicalOld.path}/stale_legacy_file.js').existsSync(), isFalse);

        // Novo manifest no caminho canonico contem key valida -> jmbcpj...
        final newManifestFile = File('${canonicalOld.path}/manifest.json');
        expect(newManifestFile.existsSync(), isTrue);
        final newManifest = jsonDecode(newManifestFile.readAsStringSync()) as Map<String, dynamic>;
        expect(newManifest['key'], isA<String>());
        expect(
          ExtensionPackager.extensionIdFromPublicKey(newManifest['key'] as String),
          equals('jmbcpjljbgjabggbblfajojeahficjgi'),
        );
      } finally {
        await tmpHome.delete(recursive: true);
      }
    });
  });
}
