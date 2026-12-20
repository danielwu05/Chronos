import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/foundation.dart' show debugPrint, visibleForTesting;
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'app_version.dart';
import 'extension_crx_core.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/simple.dart';

/// Result returned by [ExtensionPackager.packageAll].
class PackagingResult {
  final bool success;
  final String version;
  final String extensionId;
  final String? crxPath;
  final String? guardCrxPath;
  final String? xpiPath;
  final String? caCertPath;
  final String? pacPath;
  final String message;

  const PackagingResult({
    required this.success,
    required this.version,
    required this.extensionId,
    this.crxPath,
    this.guardCrxPath,
    this.xpiPath,
    this.caCertPath,
    this.pacPath,
    required this.message,
  });
}

/// Deterministic packager for Chromium CRX3 (`chronos_extension.pem`-signed),
/// Firefox XPI, local Root CA fallback, and fail-open proxy PAC assets.
class ExtensionPackager {
  static const String defaultChromeExtensionId = ExtensionCrxCore.defaultChromeExtensionId;

  /// Embedded public SubjectPublicKeyInfo (DER, base64) matching `chronos_extension.pem`.
  /// NEVER embed the private key here.
  static const String defaultChromeExtensionPublicKey =
      ExtensionCrxCore.defaultChromeExtensionPublicKey;

  static String? _debugFixedPemPath;
  static String? _debugFixedPublicKeyBase64;
  static String? _debugFixedExtensionId;

  /// Effective fixed Chrome extension ID (production constant unless overridden in tests).
  static String get expectedChromeExtensionId =>
      _debugFixedExtensionId ?? defaultChromeExtensionId;

  /// Effective fixed public key SPKI base64 (production constant unless overridden in tests).
  static String get expectedChromeExtensionPublicKey =>
      _debugFixedPublicKeyBase64 ?? defaultChromeExtensionPublicKey;

  /// Test-only hook: injects an ephemeral/test PEM as the fixed master key so tests
  /// can verify deterministic fixed-ID CRX/External Extensions behavior without the secret PEM.
  /// When [providePemPath] is false, only the expected fixed ID/public key are overridden,
  /// allowing tests to exercise `chronos_extension.pem` discovery in `rootDir`.
  @visibleForTesting
  static void debugSetTestFixedKeyFromPem(String pemPath, {bool providePemPath = true}) {
    final pubB64 = extractPublicKeyBase64FromPem(File(pemPath).readAsStringSync());
    final id = extensionIdFromPublicKey(pubB64);
    _debugFixedPemPath = providePemPath ? pemPath : null;
    _debugFixedPublicKeyBase64 = pubB64;
    _debugFixedExtensionId = id;
  }

  /// Resets the test-only fixed key hook.
  @visibleForTesting
  static void debugResetTestFixedKey() {
    _debugFixedPemPath = null;
    _debugFixedPublicKeyBase64 = null;
    _debugFixedExtensionId = null;
  }

  /// Bump whenever the packaging output changes without extension source changes.
  static const int packagingFormat = 3;

  /// Self-hosted update manifest served by `chronos_proxy` (see `local_api.rs`).
  static const String chromiumUpdateUrl = ExtensionCrxCore.chromiumUpdateUrl;
  static const String firefoxAddonId = 'chronos-focus@chronos.local';

  /// Finds the workspace/project root or bundled `<exe>/data/chronos_assets`
  /// directory holding `chronos_extension/manifest.json`.
  static String? findProjectRoot({
    String? overrideRoot,
    String? executablePathOverride,
  }) {
    final exeDir =
        File(executablePathOverride ?? Platform.resolvedExecutable).parent.path;
    final bundledAssets = '$exeDir/data/chronos_assets';
    // Installed releases must only use their own bundled assets, never a source
    // checkout found via the working directory.
    if ((overrideRoot == null || overrideRoot.isEmpty) &&
        isRunningFromInstallRoot(executablePath: executablePathOverride) &&
        File('$bundledAssets/chronos_extension/manifest.json').existsSync()) {
      return bundledAssets;
    }
    final candidates = <String>[
      if (overrideRoot != null && overrideRoot.isNotEmpty) overrideRoot,
      if (executablePathOverride != null &&
          executablePathOverride.isNotEmpty) ...[
        bundledAssets,
        exeDir,
        Directory(exeDir).parent.path,
      ],
      Directory.current.path,
      if (executablePathOverride == null || executablePathOverride.isEmpty) ...[
        bundledAssets,
        exeDir,
        Directory(exeDir).parent.path,
      ],
      '${Directory.current.path}/chronos_app',
    ];

    for (final base in candidates) {
      var cur = Directory(base);
      for (int depth = 0; depth < 6; depth++) {
        if (File('${cur.path}/chronos_extension/manifest.json').existsSync()) {
          return cur.path;
        }
        final parent = cur.parent;
        if (parent.path == cur.path) break;
        cur = parent;
      }
    }
    return null;
  }

  /// Derives the 32-char Chrome Extension ID from a 32-byte SHA-256 public key digest.
  static String extensionIdFromSpkiSha256(Uint8List sha256Digest) =>
      ExtensionCrxCore.extensionIdFromSpkiSha256(sha256Digest);

  static bool isValidChromeExtensionId(String id) =>
      ExtensionCrxCore.isValidChromeExtensionId(id);

  /// Derives the 32-char Chrome Extension ID from raw DER-encoded SubjectPublicKeyInfo bytes.
  static String extensionIdFromPublicKeyDer(Uint8List der) =>
      ExtensionCrxCore.extensionIdFromPublicKeyDer(der);

  /// Derives the 32-char Chrome Extension ID from a base64-encoded DER SubjectPublicKeyInfo string.
  static String extensionIdFromPublicKey(String publicKeyBase64) =>
      ExtensionCrxCore.extensionIdFromPublicKey(publicKeyBase64);

  /// Resolves `<exeDir>\data\chronos_assets\chronos_extension` preserving the exact
  /// path casing of the running executable (or [executablePathOverride]).
  static String? resolveLegacyWindowsAssetsExtensionDir({
    String? executablePathOverride,
  }) {
    final exe = (executablePathOverride ?? Platform.resolvedExecutable).trim();
    if (exe.isEmpty) return null;
    final lastSep = exe.lastIndexOf(RegExp(r'[\\/]'));
    if (lastSep <= 0 || lastSep >= exe.length - 1) return null;
    final exeDir = exe.substring(0, lastSep);
    final sep = exeDir.contains(r'\') ? r'\' : (exeDir.startsWith('/') ? '/' : r'\');
    return '$exeDir${sep}data${sep}chronos_assets${sep}chronos_extension';
  }

  /// Derives Chromium's unpacked extension ID on Windows from [path] encoded as UTF-16LE.
  static String? extensionIdFromWindowsPath(String path) {
    if (path.trim().isEmpty) return null;
    final units = path.codeUnits;
    final utf16Le = Uint8List(units.length * 2);
    for (int i = 0; i < units.length; i++) {
      final cu = units[i];
      utf16Le[i * 2] = cu & 0xff;
      utf16Le[i * 2 + 1] = (cu >> 8) & 0xff;
    }
    return extensionIdFromSpkiSha256(ExtensionCrxCore.sha256(utf16Le));
  }

  /// Extracts base64-encoded DER SubjectPublicKeyInfo from a PEM public or private RSA key.
  static String extractPublicKeyBase64FromPem(String pemContent) =>
      ExtensionCrxCore.extractPublicKeyBase64FromPem(pemContent);

  static void _logKeyFallback(String message, void Function(String)? logSink) {
    final full = '[ExtensionPackager] $message';
    debugPrint(full);
    logSink?.call(full);
  }

  /// Resolves the public key base64 (`manifest["key"]`) and an optional valid PEM path
  /// for CRX3 signing. If `.pem` is missing or corrupted, logs the error and falls back
  /// to the embedded public key constant [defaultChromeExtensionPublicKey].
  static ({
    String publicKeyBase64,
    String extensionId,
    String? validPemPath,
    String? pemExtensionId,
    String? warning,
  }) resolveChromePublicKey({
    String? rootDir,
    required String dataDir,
    void Function(String)? logSink,
    bool allowTestFixedKey = true,
  }) {
    if (allowTestFixedKey &&
        _debugFixedPemPath != null &&
        File(_debugFixedPemPath!).existsSync()) {
      return (
        publicKeyBase64: expectedChromeExtensionPublicKey,
        extensionId: expectedChromeExtensionId,
        validPemPath: _debugFixedPemPath,
        pemExtensionId: expectedChromeExtensionId,
        warning: null,
      );
    }

    final expectedId = expectedChromeExtensionId;
    final expectedPub = expectedChromeExtensionPublicKey;
    final candidates = <File>[
      if (rootDir != null && rootDir.isNotEmpty) File('$rootDir/chronos_extension.pem'),
      File('$dataDir/chronos_extension.pem'),
    ];
    final errors = <String>[];
    for (final f in candidates) {
      if (!f.existsSync()) continue;
      try {
        final pubB64 = extractPublicKeyBase64FromPem(f.readAsStringSync());
        final id = extensionIdFromPublicKey(pubB64);
        if (id == expectedId) {
          return (
            publicKeyBase64: pubB64,
            extensionId: id,
            validPemPath: f.path,
            pemExtensionId: id,
            warning: null,
          );
        }
        // Valid cached PEM generated locally on a machine without the master PEM.
        final msg = 'chronos_extension.pem em ${f.path} tem ID $id (esperado $expectedId); '
            'usando chave pública embutida para pasta descompactada.';
        _logKeyFallback(msg, logSink);
        return (
          publicKeyBase64: expectedPub,
          extensionId: expectedId,
          validPemPath: f.path,
          pemExtensionId: id,
          warning: msg,
        );
      } catch (e) {
        final msg = 'ERRO ao ler chronos_extension.pem corrompido (${f.path}): $e — '
            'usando chave pública embutida.';
        _logKeyFallback(msg, logSink);
        errors.add(msg);
      }
    }

    final msg = errors.isNotEmpty
        ? errors.first
        : 'ERRO: chronos_extension.pem ausente — usando chave pública embutida.';
    if (errors.isEmpty) {
      _logKeyFallback(msg, logSink);
    }
    return (
      publicKeyBase64: expectedPub,
      extensionId: expectedId,
      validPemPath: null,
      pemExtensionId: null,
      warning: msg,
    );
  }

  static String resolveHomeDir({String? homeDirOverride}) {
    if (homeDirOverride != null && homeDirOverride.isNotEmpty) return homeDirOverride;
    if (Platform.isWindows) {
      return Platform.environment['USERPROFILE'] ??
          Platform.environment['APPDATA'] ??
          Directory.current.path;
    }
    return Platform.environment['HOME'] ?? '/tmp';
  }

  static String resolveDataDir({
    String? homeDirOverride,
    String? localAppDataOverride,
    bool? isWindowsOverride,
  }) {
    final isWin = isWindowsOverride ?? Platform.isWindows;
    final home = resolveHomeDir(homeDirOverride: homeDirOverride);
    if (isWin) {
      final dirs = WindowsPlatformServices.resolveBaseDirs(
        homeOverride: home,
        localAppDataOverride: localAppDataOverride,
      );
      return WindowsPlatformServices.joinPath(dirs.localAppData, 'chronos');
    }
    return '$home/.local/share/chronos';
  }

  static String resolveCanonicalUnpackedDir({
    String? homeDirOverride,
    String? localAppDataOverride,
    bool? isWindowsOverride,
  }) {
    final isWin = isWindowsOverride ?? Platform.isWindows;
    final dataDir = resolveDataDir(
      homeDirOverride: homeDirOverride,
      localAppDataOverride: localAppDataOverride,
      isWindowsOverride: isWin,
    );
    return isWin ? WindowsPlatformServices.joinPath(dataDir, 'extension') : '$dataDir/extension';
  }

  /// Converts a pubspec-style app version (e.g. `1.3.0+6` or `2.0.0`) into a
  /// 4-part Chrome/Firefox extension version (`1.3.0.6` or `2.0.0.0`).
  /// Throws [FormatException] if any segment exceeds Chrome's 65535 limit or is invalid.
  static String extensionVersionFromAppVersion(String rawVersion) =>
      ExtensionCrxCore.extensionVersionFromAppVersion(rawVersion);

  /// Reads the `version:` field from `<rootDir>/pubspec.yaml`, if present.
  static String? readPubspecVersion(String? rootDir) =>
      ExtensionCrxCore.readPubspecVersion(rootDir);

  static String? _resolveDerivedAppExtensionVersion({
    String? rootDir,
    String? appVersionOverride,
  }) =>
      ExtensionCrxCore.resolveDerivedAppExtensionVersion(
        rootDir: rootDir,
        appVersionOverride: appVersionOverride,
        currentAppVersion: appVersion,
      );

  /// Compares dotted semantic versions like `1.1.0` vs `1.0.2`.
  static int compareVersions(String a, String b) =>
      ExtensionCrxCore.compareVersions(a, b);

  static String bumpPatchVersion(String v) =>
      ExtensionCrxCore.bumpPatchVersion(v);

  /// Encodes an unsigned protobuf varint cleanly.
  static Uint8List encodeVarint(int value) => ExtensionCrxCore.encodeVarint(value);

  static Uint8List encodeProtoBytesField(int fieldNumber, Uint8List payload) =>
      ExtensionCrxCore.encodeProtoBytesField(fieldNumber, payload);

  static Uint8List uint32Le(int value) => ExtensionCrxCore.uint32Le(value);

  /// Builds a Chrome-spec CRX3 archive from [zipBytes] signed with RSA [pemPath].
  static Future<({Uint8List crxBytes, String extensionId})> buildCrx3Bytes({
    required Uint8List zipBytes,
    required String pemPath,
  }) =>
      ExtensionCrxCore.buildCrx3Bytes(zipBytes: zipBytes, pemPath: pemPath);

  /// Ensures `~/.local/share/chronos/ca/chronos-proxy-ca.{crt,key}` and `proxy.pac` exist.
  static Future<({String? caCertPath, String? pacPath})> ensureProxyCaAndPac({
    String? homeDirOverride,
    bool? antiCheatActiveOverride,
  }) async {
    final home = homeDirOverride ?? Platform.environment['HOME'] ?? '/tmp';
    final chronosDir = Directory('$home/.local/share/chronos');
    final caDir = Directory('${chronosDir.path}/ca');
    await caDir.create(recursive: true);

    final caCertFile = File('${caDir.path}/chronos-proxy-ca.crt');
    final caKeyFile = File('${caDir.path}/chronos-proxy-ca.key');

    if (!caCertFile.existsSync() || !caKeyFile.existsSync()) {
      final res = await Process.run('openssl', [
        'req',
        '-x509',
        '-newkey',
        'rsa:2048',
        '-nodes',
        '-keyout',
        caKeyFile.path,
        '-out',
        caCertFile.path,
        '-days',
        '3650',
        '-subj',
        '/O=Chronos Focus/CN=Chronos Local Focus CA',
        '-addext',
        'basicConstraints=critical,CA:TRUE,pathlen:0',
        '-addext',
        'keyUsage=critical,keyCertSign,cRLSign',
        '-addext',
        'subjectKeyIdentifier=hash',
      ]);
      if (res.exitCode == 0) {
        await Process.run('chmod', ['0600', caKeyFile.path]);
        await Process.run('chmod', ['0644', caCertFile.path]);
      }
    }

    bool acActive = antiCheatActiveOverride ?? false;
    if (antiCheatActiveOverride == null) {
      try {
        acActive = (await getAntiCheatState()).isActive;
      } catch (_) {}
    }
    final pacContent = WebBlockServer.buildProxyPacContent(antiCheatActive: acActive);
    final pacFile = File('${chronosDir.path}/proxy.pac');
    await pacFile.writeAsString(pacContent, flush: true);
    await Process.run('chmod', ['0644', pacFile.path]);
    final caPacFile = File('${caDir.path}/proxy.pac');
    await caPacFile.writeAsString(pacContent, flush: true);
    await Process.run('chmod', ['0644', caPacFile.path]);

    return (
      caCertPath: caCertFile.existsSync() ? caCertFile.path : null,
      pacPath: pacFile.existsSync() ? pacFile.path : null,
    );
  }

  /// Computes a lightweight FNV-1a 64-bit style digest of all source files inside [dir].
  static String _computeDirectoryDigest(Directory dir, {Set<String> excludeExt = const {'.crx', '.xpi', '.pem'}}) {
    if (!dir.existsSync()) return '';
    final entries = dir
        .listSync(recursive: true)
        .whereType<File>()
        .where((f) {
          final lower = f.path.toLowerCase();
          return !excludeExt.any((ext) => lower.endsWith(ext));
        })
        .toList()
      ..sort((a, b) => a.path.compareTo(b.path));

    // FNV-1a 64-bit on native ints (wrap-around multiplication); BigInt per byte was far
    // too slow for the bundled image model (several MB).
    var hash = -3750763034362895579; // 14695981039346656037 as signed 64-bit
    const prime = 1099511628211;

    for (final file in entries) {
      final rel = file.path.substring(dir.path.length);
      final nameBytes = utf8.encode(rel);
      List<int> bodyBytes;
      if (rel == '/manifest.json') {
        try {
          final parsed = jsonDecode(file.readAsStringSync()) as Map<String, dynamic>;
          parsed.remove('version');
          bodyBytes = utf8.encode(jsonEncode(parsed));
        } catch (_) {
          bodyBytes = file.readAsBytesSync();
        }
      } else {
        bodyBytes = file.readAsBytesSync();
      }
      for (final b in nameBytes) {
        hash = (hash ^ b) * prime;
      }
      for (final b in bodyBytes) {
        hash = (hash ^ b) * prime;
      }
    }
    return hash.toUnsigned(64).toRadixString(16);
  }

  static Future<void> _copyExtensionDir(Directory src, Directory dst) =>
      ExtensionCrxCore.copyExtensionDir(src, dst);

  /// Returns true when a `.xpi` ZIP package contains Mozilla's signature (`META-INF/mozilla.rsa`).
  static bool xpiHasMozillaSignature(File xpiFile) {
    if (!xpiFile.existsSync()) return false;
    try {
      final bytes = xpiFile.readAsBytesSync();
      if (bytes.length < 32 || bytes[0] != 0x50 || bytes[1] != 0x4B) return false;
      final marker = utf8.encode('META-INF/mozilla.rsa');
      for (int i = 0; i <= bytes.length - marker.length; i++) {
        if (bytes[i] != marker[0]) continue;
        var matched = true;
        for (int j = 1; j < marker.length; j++) {
          if (bytes[i + j] != marker[j]) {
            matched = false;
            break;
          }
        }
        if (matched) return true;
      }
    } catch (_) {}
    return false;
  }

  /// Reads `manifest.json` -> `version` from an `.xpi` ZIP package (including
  /// Mozilla-signed XPIs whose local headers use data descriptors).
  static String? readXpiManifestVersion(File xpiFile) =>
      ExtensionCrxCore.readZipManifestVersion(xpiFile);

  static File? _findPreSignedFirefoxXpi({
    required String chronosDataPath,
    String? rootDir,
  }) {
    final candidates = <String>[
      '$chronosDataPath/chronos-signed.xpi',
      if (rootDir != null && rootDir.isNotEmpty) '$rootDir/chronos_extension_firefox/signed.xpi',
    ];
    File? best;
    String? bestVer;
    for (final p in candidates) {
      final f = File(p);
      if (!xpiHasMozillaSignature(f)) continue;
      final ver = readXpiManifestVersion(f);
      if (best == null) {
        best = f;
        bestVer = ver;
      } else if (ver != null && (bestVer == null || compareVersions(ver, bestVer) > 0)) {
        best = f;
        bestVer = ver;
      }
    }
    return best;
  }

  static void _copyExtensionDirSync(Directory src, Directory dst) =>
      ExtensionCrxCore.copyExtensionDirSync(src, dst);

  static void _cleanupLegacyUnpackedDirs({
    required String home,
    required String dataDir,
    required String canonicalUnpackedDir,
    required bool isWindows,
  }) {
    final normCanonical = canonicalUnpackedDir.replaceAll(r'\', '/').toLowerCase();
    final legacyCandidates = <String>[
      '$dataDir/chronos_extension',
      if (isWindows) '$home/.local/share/chronos/extension',
      if (isWindows) '$home/.local/share/chronos/chronos_extension',
    ];
    for (final candidate in legacyCandidates) {
      final normCand = candidate.replaceAll(r'\', '/').toLowerCase();
      if (normCand == normCanonical) continue;
      final dir = Directory(candidate);
      if (dir.existsSync()) {
        try {
          dir.deleteSync(recursive: true);
        } catch (_) {}
      }
    }
    for (final parentPath in <String>{dataDir, if (isWindows) '$home/.local/share/chronos'}) {
      final parent = Directory(parentPath);
      if (!parent.existsSync()) continue;
      try {
        for (final entity in parent.listSync(recursive: false)) {
          if (entity is! Directory) continue;
          final base = entity.uri.pathSegments.lastWhere((s) => s.isNotEmpty, orElse: () => '');
          if (base.startsWith('.extension_old_') || base.startsWith('.extension_next_')) {
            try {
              entity.deleteSync(recursive: true);
            } catch (_) {}
          }
        }
      } catch (_) {}
    }
  }

  /// Synchronously prepares the unpacked Chromium extension directory with deterministic `"key"`
  /// in `manifest.json` (used by synchronous path getters and async installers alike).
  static ({
    bool success,
    String unpackedDir,
    String extensionId,
    String version,
    String? warning,
    String message,
  }) prepareUnpackedExtensionSync({
    String? projectRootOverride,
    String? homeDirOverride,
    String? localAppDataOverride,
    bool? isWindowsOverride,
    String? appVersionOverride,
    void Function(String)? logSink,
  }) {
    final isWin = isWindowsOverride ?? Platform.isWindows;
    final home = resolveHomeDir(homeDirOverride: homeDirOverride);
    final dataDir = resolveDataDir(
      homeDirOverride: home,
      localAppDataOverride: localAppDataOverride,
      isWindowsOverride: isWin,
    );
    final unpackedDir = resolveCanonicalUnpackedDir(
      homeDirOverride: home,
      localAppDataOverride: localAppDataOverride,
      isWindowsOverride: isWin,
    );
    Directory(dataDir).createSync(recursive: true);

    final root = findProjectRoot(overrideRoot: projectRootOverride);
    final srcDir = (root != null && File('$root/chronos_extension/manifest.json').existsSync())
        ? Directory('$root/chronos_extension')
        : Directory(unpackedDir);
    final srcManifestFile = File('${srcDir.path}/manifest.json');
    if (!srcDir.existsSync() || !srcManifestFile.existsSync()) {
      return (
        success: false,
        unpackedDir: unpackedDir,
        extensionId: defaultChromeExtensionId,
        version: '0.0.0',
        warning: null,
        message: tr.fonteExtensaoNaoEncontrada,
      );
    }

    final keyInfo = resolveChromePublicKey(
      rootDir: root,
      dataDir: dataDir,
      logSink: logSink,
      allowTestFixedKey: !isWin,
    );

    final metaFile = File('$dataDir/.ext_build_meta.json');
    Map<String, dynamic> meta = {};
    if (metaFile.existsSync()) {
      try {
        meta = jsonDecode(metaFile.readAsStringSync()) as Map<String, dynamic>;
      } catch (_) {}
    }
    final srcManifest = jsonDecode(srcManifestFile.readAsStringSync()) as Map<String, dynamic>;
    final srcVersion = (srcManifest['version'] ?? '1.1.0').toString();
    final derivedExtVersion = _resolveDerivedAppExtensionVersion(
      rootDir: root,
      appVersionOverride: appVersionOverride,
    );
    final baseVersion = (derivedExtVersion != null &&
            compareVersions(derivedExtVersion, srcVersion) > 0)
        ? derivedExtVersion
        : srcVersion;
    final lastVersion = (meta['version'] ?? '1.0.0').toString();
    final buildVersion = compareVersions(lastVersion, baseVersion) > 0 ? lastVersion : baseVersion;

    final stageTempDir = Directory.systemTemp.createTempSync('chronos_unpacked_stage_');
    try {
      final stageChrome = Directory('${stageTempDir.path}/chrome');
      _copyExtensionDirSync(srcDir, stageChrome);

      final outManifest = Map<String, dynamic>.from(srcManifest)
        ..['version'] = buildVersion
        ..['key'] = keyInfo.publicKeyBase64;
      outManifest.remove('update_url');

      final manifestStr = const JsonEncoder.withIndent('  ').convert(outManifest);
      File('${stageChrome.path}/manifest.json').writeAsStringSync('$manifestStr\n', flush: true);

      final dstDir = Directory(unpackedDir);
      final nextUnpacked = Directory('$dataDir/.extension_next_$pid');
      _copyExtensionDirSync(stageChrome, nextUnpacked);
      final backupUnpacked = Directory('$dataDir/.extension_old_$pid');
      if (backupUnpacked.existsSync()) {
        try { backupUnpacked.deleteSync(recursive: true); } catch (_) {}
      }
      if (dstDir.existsSync()) {
        try { dstDir.renameSync(backupUnpacked.path); } catch (_) {}
      }
      try {
        if (dstDir.existsSync()) {
          dstDir.deleteSync(recursive: true);
        }
        nextUnpacked.renameSync(dstDir.path);
      } catch (_) {
        _copyExtensionDirSync(stageChrome, dstDir);
      }
      if (backupUnpacked.existsSync()) {
        try { backupUnpacked.deleteSync(recursive: true); } catch (_) {}
      }

      _cleanupLegacyUnpackedDirs(
        home: home,
        dataDir: dataDir,
        canonicalUnpackedDir: unpackedDir,
        isWindows: isWin,
      );

      return (
        success: true,
        unpackedDir: unpackedDir,
        extensionId: keyInfo.extensionId,
        version: buildVersion,
        warning: keyInfo.warning,
        message: tr.extensaoDescompactadaPronta(buildVersion, keyInfo.extensionId),
      );
    } finally {
      try {
        stageTempDir.deleteSync(recursive: true);
      } catch (_) {}
    }
  }

  /// Prepares the unpacked Chromium extension directory with deterministic `"key"` in `manifest.json`.
  static Future<({
    bool success,
    String unpackedDir,
    String extensionId,
    String version,
    String? warning,
    String message,
  })> prepareUnpackedExtension({
    String? projectRootOverride,
    String? homeDirOverride,
    String? localAppDataOverride,
    bool? isWindowsOverride,
    String? appVersionOverride,
    void Function(String)? logSink,
  }) async {
    return prepareUnpackedExtensionSync(
      projectRootOverride: projectRootOverride,
      homeDirOverride: homeDirOverride,
      localAppDataOverride: localAppDataOverride,
      isWindowsOverride: isWindowsOverride,
      appVersionOverride: appVersionOverride,
      logSink: logSink,
    );
  }

  static Future<void> _writeBytesAtomic(File dst, List<int> bytes) async {
    await dst.parent.create(recursive: true);
    final tmp = File('${dst.path}.tmp.$pid.${DateTime.now().microsecondsSinceEpoch}');
    await tmp.writeAsBytes(bytes, flush: true);
    await tmp.rename(dst.path);
  }

  static Future<void> _swapUnpackedExtensionDir({
    required Directory stageChromeDir,
    required Directory userUnpackedDir,
    required String chronosDataPath,
    required String home,
  }) async {
    final nextUnpacked = Directory('$chronosDataPath/.extension_next_$pid');
    await _copyExtensionDir(stageChromeDir, nextUnpacked);
    final backupUnpacked = Directory('$chronosDataPath/.extension_old_$pid');
    if (backupUnpacked.existsSync()) {
      try {
        await backupUnpacked.delete(recursive: true);
      } catch (_) {}
    }
    if (userUnpackedDir.existsSync()) {
      try {
        await userUnpackedDir.rename(backupUnpacked.path);
      } catch (_) {}
    }
    try {
      if (userUnpackedDir.existsSync()) {
        await userUnpackedDir.delete(recursive: true);
      }
      await nextUnpacked.rename(userUnpackedDir.path);
    } catch (_) {
      await _copyExtensionDir(stageChromeDir, userUnpackedDir);
    }
    if (backupUnpacked.existsSync()) {
      try {
        await backupUnpacked.delete(recursive: true);
      } catch (_) {}
    }
    _cleanupLegacyUnpackedDirs(
      home: home,
      dataDir: chronosDataPath,
      canonicalUnpackedDir: userUnpackedDir.path,
      isWindows: false,
    );
  }

  static Future<void> _writeGuardUpdateXml({
    required String chronosDataPath,
    required Directory guardBuildDir,
    required String extensionId,
    required String version,
  }) async {
    final updateXml = '''<?xml version='1.0' encoding='UTF-8'?>
<gupdate xmlns='http://www.google.com/update2/response' protocol='2.0'>
  <app appid='$extensionId'>
    <updatecheck codebase='file:///usr/local/share/chronos/chronos.crx' version='$version' />
  </app>
</gupdate>
''';
    await File('$chronosDataPath/guard/update.xml').writeAsString(updateXml, flush: true);
    await File('${guardBuildDir.path}/update.xml').writeAsString(updateXml, flush: true);
  }

  static bool _bytesEqual(List<int> a, List<int> b) {
    if (a.length != b.length) return false;
    for (int i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }

  /// Packages signed CRX3, unpacked local Chromium extension, Firefox XPI, CA cert & PAC.
  static Future<PackagingResult> packageAll({
    String? projectRootOverride,
    String? homeDirOverride,
    String? localAppDataOverride,
    bool? isWindowsOverride,
    bool forceRebuild = false,
    String? appVersionOverride,
    bool? antiCheatActiveOverride,
    void Function(String)? logSink,
  }) async {
    final isWin = isWindowsOverride ?? Platform.isWindows;
    if (isWin) {
      final unpacked = await prepareUnpackedExtension(
        projectRootOverride: projectRootOverride,
        homeDirOverride: homeDirOverride,
        localAppDataOverride: localAppDataOverride,
        isWindowsOverride: true,
        appVersionOverride: appVersionOverride,
        logSink: logSink,
      );
      return PackagingResult(
        success: unpacked.success,
        version: unpacked.version,
        extensionId: unpacked.extensionId,
        message: unpacked.message,
      );
    }

    final effectiveAppVersion = appVersionOverride ?? appVersion;
    final isRelease = !effectiveAppVersion.endsWith('-dev');
    final expectedId = expectedChromeExtensionId;
    final expectedPub = expectedChromeExtensionPublicKey;

    final home = resolveHomeDir(homeDirOverride: homeDirOverride);
    final chronosDataDir = Directory('$home/.local/share/chronos');
    await chronosDataDir.create(recursive: true);
    final caPac = await ensureProxyCaAndPac(
      homeDirOverride: home,
      antiCheatActiveOverride: antiCheatActiveOverride,
    );

    final root = findProjectRoot(overrideRoot: projectRootOverride);
    final srcChromeDir = root != null
        ? Directory('$root/chronos_extension')
        : Directory('${chronosDataDir.path}/extension');
    if (!srcChromeDir.existsSync() || !File('${srcChromeDir.path}/manifest.json').existsSync()) {
      return PackagingResult(
        success: false,
        version: '0.0.0',
        extensionId: expectedId,
        caCertPath: caPac.caCertPath,
        pacPath: caPac.pacPath,
        message: tr.fonteExtensaoNaoEncontrada,
      );
    }

    final metaFile = File('${chronosDataDir.path}/.ext_build_meta.json');
    Map<String, dynamic> meta = {};
    if (metaFile.existsSync()) {
      try {
        meta = jsonDecode(await metaFile.readAsString()) as Map<String, dynamic>;
      } catch (_) {}
    }

    final srcManifestRaw = await File('${srcChromeDir.path}/manifest.json').readAsString();
    final srcManifest = jsonDecode(srcManifestRaw) as Map<String, dynamic>;
    final srcVersion = (srcManifest['version'] ?? '1.1.0').toString();
    final lastVersion = (meta['version'] ?? '1.0.0').toString();
    final lastDigest = (meta['chromeDigest'] ?? '').toString();
    final lastFfDigest = (meta['firefoxDigest'] ?? '').toString();
    var curDigest = '${_computeDirectoryDigest(srcChromeDir)}-f$packagingFormat';
    final srcFirefoxDir = root != null ? Directory('$root/chronos_extension_firefox') : null;
    var curFfDigest = (srcFirefoxDir != null && srcFirefoxDir.existsSync())
        ? _computeDirectoryDigest(srcFirefoxDir)
        : '';

    final builtBy = (meta['appVersion'] ?? '').toString();
    final olderRelease = isRelease &&
        builtBy.isNotEmpty &&
        !builtBy.endsWith('-dev') &&
        ExtensionCrxCore.compareAppVersions(builtBy, effectiveAppVersion) > 0;
    if (olderRelease && lastDigest.isNotEmpty) {
      curDigest = lastDigest;
      curFfDigest = lastFfDigest;
    }

    final guardBuildDir = Directory('${chronosDataDir.path}/guard/build');
    final guardCrxFile = File('${guardBuildDir.path}/chronos.crx');
    final userCrxFile = File('${chronosDataDir.path}/chronos_extension.crx');
    final userUnpackedDir = Directory('${chronosDataDir.path}/extension');

    bool unpackedHasValidKey = false;
    final unpackedManFile = File('${userUnpackedDir.path}/manifest.json');
    if (unpackedManFile.existsSync()) {
      try {
        final existing = jsonDecode(unpackedManFile.readAsStringSync()) as Map<String, dynamic>;
        final k = existing['key']?.toString() ?? '';
        unpackedHasValidKey = k.isNotEmpty && extensionIdFromPublicKey(k) == expectedId;
      } catch (_) {}
    }

    late String buildVersion;
    late String resolvedId;
    bool preserveOlderMeta = false;

    final stageTempDir = await Directory.systemTemp.createTemp('chronos_pkg_stage_');
    try {
      if (isRelease) {
        final prebuiltCrx = root != null ? File('$root/chronos_extension.crx') : null;
        if (prebuiltCrx == null || !prebuiltCrx.existsSync()) {
          final msg =
              'Prebuilt release CRX missing (expected ${root ?? "<bundle>"}/chronos_extension.crx).';
          _logKeyFallback(msg, logSink);
          return PackagingResult(
            success: false,
            version: '0.0.0',
            extensionId: expectedId,
            caCertPath: caPac.caCertPath,
            pacPath: caPac.pacPath,
            message: msg,
          );
        }

        final prebuiltBytes = await prebuiltCrx.readAsBytes();
        final crxCheck = await ExtensionCrxCore.inspectAndValidateCrx3(
          prebuiltBytes,
          expectedExtensionId: expectedId,
        );
        if (!crxCheck.valid || crxCheck.version == null) {
          final msg = crxCheck.error ?? 'Prebuilt release CRX failed validation.';
          _logKeyFallback(msg, logSink);
          return PackagingResult(
            success: false,
            version: '0.0.0',
            extensionId: expectedId,
            caCertPath: caPac.caCertPath,
            pacPath: caPac.pacPath,
            message: msg,
          );
        }

        // Migration from legacy random-key Linux installs: remove any local private PEM
        // and any registered random extension IDs without touching release bundle assets.
        final cachedPem = File('${chronosDataDir.path}/chronos_extension.pem');
        if (cachedPem.existsSync()) {
          try {
            await cachedPem.delete();
          } catch (_) {}
        }
        WebBlockServer.clearRegisteredChromeExtensionIds(dataDirOverride: chronosDataDir.path);

        resolvedId = expectedId;
        final crxVersion = crxCheck.version!;
        bool keepExistingNewer = false;
        if (olderRelease && userCrxFile.existsSync() && guardCrxFile.existsSync()) {
          final existingCheck = await ExtensionCrxCore.inspectAndValidateCrx3(
            await userCrxFile.readAsBytes(),
            expectedExtensionId: expectedId,
          );
          if (existingCheck.valid &&
              existingCheck.version != null &&
              compareVersions(existingCheck.version!, crxVersion) >= 0) {
            keepExistingNewer = true;
          }
        }

        if (keepExistingNewer) {
          preserveOlderMeta = true;
          buildVersion = compareVersions(lastVersion, crxVersion) > 0 ? lastVersion : crxVersion;
        } else {
          buildVersion = crxVersion;
          await guardBuildDir.create(recursive: true);

          final needGuardWrite =
              !guardCrxFile.existsSync() || !_bytesEqual(await guardCrxFile.readAsBytes(), prebuiltBytes);
          final needUserWrite =
              !userCrxFile.existsSync() || !_bytesEqual(await userCrxFile.readAsBytes(), prebuiltBytes);
          if (needGuardWrite) {
            await _writeBytesAtomic(guardCrxFile, prebuiltBytes);
          }
          if (needUserWrite) {
            await _writeBytesAtomic(userCrxFile, prebuiltBytes);
          }
          if (needGuardWrite || needUserWrite) {
            await Process.run('chmod', ['0644', guardCrxFile.path, userCrxFile.path]);
          }

          final unpackedVer = () {
            if (!unpackedManFile.existsSync()) return '';
            try {
              final m = jsonDecode(unpackedManFile.readAsStringSync());
              return (m is Map) ? (m['version']?.toString() ?? '') : '';
            } catch (_) {
              return '';
            }
          }();
          final needUnpackedSync = !unpackedHasValidKey ||
              unpackedVer != buildVersion ||
              lastDigest != curDigest;
          if (needUnpackedSync) {
            final chromeStageDir = Directory('${stageTempDir.path}/chrome');
            await ExtensionCrxCore.stageChromeExtensionDir(
              srcChromeDir: srcChromeDir,
              dstStageDir: chromeStageDir,
              buildVersion: buildVersion,
              publicKeyBase64: crxCheck.publicKeyBase64 ?? expectedPub,
              updateUrl: chromiumUpdateUrl,
            );
            await _swapUnpackedExtensionDir(
              stageChromeDir: chromeStageDir,
              userUnpackedDir: userUnpackedDir,
              chronosDataPath: chronosDataDir.path,
              home: home,
            );
          }

          await _writeGuardUpdateXml(
            chronosDataPath: chronosDataDir.path,
            guardBuildDir: guardBuildDir,
            extensionId: resolvedId,
            version: buildVersion,
          );
        }
      } else {
        // Dev (-dev) keeps existing flow: pem in root/dataDir, or local RSA fallback.
        final keyInfo = resolveChromePublicKey(
          rootDir: root,
          dataDir: chronosDataDir.path,
          logSink: logSink,
        );
        String pemPath;
        String crxPublicKeyB64 = keyInfo.publicKeyBase64;
        final cachedPem = File('${chronosDataDir.path}/chronos_extension.pem');
        final rootPem = root != null ? File('$root/chronos_extension.pem') : null;
        if (keyInfo.validPemPath != null) {
          pemPath = keyInfo.validPemPath!;
          crxPublicKeyB64 = extractPublicKeyBase64FromPem(File(pemPath).readAsStringSync());
          if (rootPem != null && pemPath == rootPem.path && !cachedPem.existsSync()) {
            await rootPem.copy(cachedPem.path);
            await Process.run('chmod', ['0600', cachedPem.path]);
          }
        } else {
          if (cachedPem.existsSync()) {
            try {
              await cachedPem.delete();
            } catch (_) {}
          }
          final genRes = await Process.run('openssl', [
            'genpkey',
            '-algorithm',
            'RSA',
            '-pkeyopt',
            'rsa_keygen_bits:2048',
            '-out',
            cachedPem.path,
          ]);
          if (genRes.exitCode != 0) {
            return PackagingResult(
              success: false,
              version: '0.0.0',
              extensionId: expectedId,
              caCertPath: caPac.caCertPath,
              pacPath: caPac.pacPath,
              message: tr.falhaChaveRsa('${genRes.stderr}'),
            );
          }
          await Process.run('chmod', ['0600', cachedPem.path]);
          pemPath = cachedPem.path;
          try {
            crxPublicKeyB64 = extractPublicKeyBase64FromPem(await cachedPem.readAsString());
          } catch (_) {
            crxPublicKeyB64 = expectedPub;
          }
        }

        final derivedExtVersion = _resolveDerivedAppExtensionVersion(
          rootDir: root,
          appVersionOverride: appVersionOverride,
        );
        buildVersion = (derivedExtVersion != null &&
                compareVersions(derivedExtVersion, srcVersion) > 0)
            ? derivedExtVersion
            : srcVersion;
        if (compareVersions(lastVersion, buildVersion) > 0) {
          buildVersion = lastVersion;
        }
        final contentChanged = (lastDigest.isNotEmpty && lastDigest != curDigest) ||
            (lastFfDigest.isNotEmpty && curFfDigest.isNotEmpty && lastFfDigest != curFfDigest);
        if (contentChanged && compareVersions(buildVersion, lastVersion) <= 0) {
          buildVersion = bumpPatchVersion(buildVersion);
        }

        final needCrxRebuild = forceRebuild ||
            lastDigest != curDigest ||
            (curFfDigest.isNotEmpty && lastFfDigest != curFfDigest) ||
            !guardCrxFile.existsSync() ||
            !userCrxFile.existsSync() ||
            !unpackedHasValidKey ||
            compareVersions(buildVersion, lastVersion) != 0;

        resolvedId = (meta['extensionId'] ?? expectedId).toString();
        if (!isValidChromeExtensionId(resolvedId)) {
          resolvedId = expectedId;
        }

        if (needCrxRebuild) {
          await guardBuildDir.create(recursive: true);
          final chromeStageDir = Directory('${stageTempDir.path}/chrome');
          final buildManifest = await ExtensionCrxCore.stageChromeExtensionDir(
            srcChromeDir: srcChromeDir,
            dstStageDir: chromeStageDir,
            buildVersion: buildVersion,
            publicKeyBase64: crxPublicKeyB64,
            updateUrl: chromiumUpdateUrl,
          );

          final tmpZip = File('${stageTempDir.path}/chronos_tmp.zip');
          final zipRes = await Process.run(
            'zip',
            ['-rq', '-X', tmpZip.path, '.'],
            workingDirectory: chromeStageDir.path,
          );
          if (zipRes.exitCode != 0 || !tmpZip.existsSync()) {
            return PackagingResult(
              success: false,
              version: buildVersion,
              extensionId: resolvedId,
              caCertPath: caPac.caCertPath,
              pacPath: caPac.pacPath,
              message: tr.falhaCompactarExtensao('${zipRes.stderr}'),
            );
          }

          final zipBytes = await tmpZip.readAsBytes();
          final crxOut = await buildCrx3Bytes(zipBytes: zipBytes, pemPath: pemPath);
          resolvedId = crxOut.extensionId;

          if (resolvedId != expectedId) {
            WebBlockServer.registerChromeExtensionId(
              resolvedId,
              dataDirOverride: chronosDataDir.path,
            );
          } else {
            WebBlockServer.clearRegisteredChromeExtensionIds(dataDirOverride: chronosDataDir.path);
          }

          await _writeBytesAtomic(guardCrxFile, crxOut.crxBytes);
          await _writeBytesAtomic(userCrxFile, crxOut.crxBytes);
          await Process.run('chmod', ['0644', guardCrxFile.path, userCrxFile.path]);

          if (root != null) {
            try {
              final rootCrx = File('$root/chronos_extension.crx');
              await _writeBytesAtomic(rootCrx, crxOut.crxBytes);
              await Process.run('chmod', ['0644', rootCrx.path]);
            } catch (_) {}
          }

          if (crxPublicKeyB64 != keyInfo.publicKeyBase64) {
            final unpackedManifest = Map<String, dynamic>.from(buildManifest)
              ..['key'] = keyInfo.publicKeyBase64;
            await File('${chromeStageDir.path}/manifest.json').writeAsString(
              '${const JsonEncoder.withIndent('  ').convert(unpackedManifest)}\n',
              flush: true,
            );
          }

          await _swapUnpackedExtensionDir(
            stageChromeDir: chromeStageDir,
            userUnpackedDir: userUnpackedDir,
            chronosDataPath: chronosDataDir.path,
            home: home,
          );

          await _writeGuardUpdateXml(
            chronosDataPath: chronosDataDir.path,
            guardBuildDir: guardBuildDir,
            extensionId: resolvedId,
            version: buildVersion,
          );
        }
      }

      // Preserve a user-supplied Mozilla-signed XPI (`META-INF/mozilla.rsa`) when present;
      // otherwise build a fresh unsigned Firefox XPI in an isolated temp staging directory.
      String? outXpiPath;
      final preSignedXpi = _findPreSignedFirefoxXpi(
        chronosDataPath: chronosDataDir.path,
        rootDir: root,
      );
      if (preSignedXpi != null) {
        final userXpi = File('${chronosDataDir.path}/$firefoxAddonId.xpi');
        final tmpUserXpi = File('${userXpi.path}.tmp.$pid.${DateTime.now().microsecondsSinceEpoch}');
        await preSignedXpi.copy(tmpUserXpi.path);
        await tmpUserXpi.rename(userXpi.path);
        outXpiPath = userXpi.path;
        try {
          await guardBuildDir.create(recursive: true);
          final tmpGuardXpi = File('${guardBuildDir.path}/chronos.tmp.$pid.xpi');
          await preSignedXpi.copy(tmpGuardXpi.path);
          await tmpGuardXpi.rename('${guardBuildDir.path}/chronos.xpi');
        } catch (_) {}
      } else if (srcFirefoxDir != null &&
          srcFirefoxDir.existsSync() &&
          File('${srcFirefoxDir.path}/manifest.json').existsSync()) {
        final stagingFfDir = Directory('${stageTempDir.path}/firefox');
        await _copyExtensionDir(srcFirefoxDir, stagingFfDir);

        final ffManifestFile = File('${stagingFfDir.path}/manifest.json');
        final ffManifest = jsonDecode(await ffManifestFile.readAsString()) as Map<String, dynamic>;
        ffManifest['version'] = buildVersion;
        await ffManifestFile.writeAsString(
          '${const JsonEncoder.withIndent('  ').convert(ffManifest)}\n',
          flush: true,
        );

        final stagedXpi = File('${stageTempDir.path}/addon.xpi');
        final ffZip = await Process.run(
          'zip',
          ['-rq', '-X', stagedXpi.path, '.'],
          workingDirectory: stagingFfDir.path,
        );
        if (ffZip.exitCode == 0 && stagedXpi.existsSync()) {
          final userXpi = File('${chronosDataDir.path}/$firefoxAddonId.xpi');
          final tmpUserXpi = File('${userXpi.path}.tmp.$pid.${DateTime.now().microsecondsSinceEpoch}');
          await stagedXpi.copy(tmpUserXpi.path);
          await tmpUserXpi.rename(userXpi.path);
          outXpiPath = userXpi.path;

          try {
            await guardBuildDir.create(recursive: true);
            final tmpGuardXpi = File('${guardBuildDir.path}/chronos.tmp.$pid.xpi');
            await stagedXpi.copy(tmpGuardXpi.path);
            await tmpGuardXpi.rename('${guardBuildDir.path}/chronos.xpi');
          } catch (_) {}

          if (root != null && !isRelease) {
            try {
              final tmpRootXpi = File('$root/chronos_extension_firefox.tmp.$pid.xpi');
              await stagedXpi.copy(tmpRootXpi.path);
              await tmpRootXpi.rename('$root/chronos_extension_firefox.xpi');
              final tmpBundledXpi = File('$root/chronos_extension_firefox/$firefoxAddonId.tmp.$pid.xpi');
              await stagedXpi.copy(tmpBundledXpi.path);
              await tmpBundledXpi.rename('$root/chronos_extension_firefox/$firefoxAddonId.xpi');
            } catch (_) {}
          }
        }
      }

      if (!preserveOlderMeta) {
        final metaTmp = File('${metaFile.path}.tmp.$pid.${DateTime.now().microsecondsSinceEpoch}');
        await metaTmp.writeAsString(
          jsonEncode({
            'version': buildVersion,
            'chromeDigest': curDigest,
            'firefoxDigest': curFfDigest,
            'appVersion': olderRelease ? builtBy : effectiveAppVersion,
            'extensionId': resolvedId,
            'updatedAt': DateTime.now().toIso8601String(),
          }),
          flush: true,
        );
        await metaTmp.rename(metaFile.path);
      }

      return PackagingResult(
        success: true,
        version: buildVersion,
        extensionId: resolvedId,
        crxPath: userCrxFile.existsSync() ? userCrxFile.path : null,
        guardCrxPath: guardCrxFile.existsSync() ? guardCrxFile.path : null,
        xpiPath: outXpiPath,
        caCertPath: caPac.caCertPath,
        pacPath: caPac.pacPath,
        message: tr.pacotesCrxXpiProntos(buildVersion, resolvedId),
      );
    } finally {
      try {
        await stageTempDir.delete(recursive: true);
      } catch (_) {}
    }
  }

  /// Generates clean store-ready ZIP files for Chrome Web Store and Microsoft Edge Add-ons
  /// under [distDirOverride] or `<project_root>/dist`.
  /// Strips developer keys, update URLs, and developer-only docs.
  static Future<({
    bool success,
    String message,
    String? chromeZipPath,
    String? edgeZipPath,
    String version,
  })> packageStoreExtensions({
    String? projectRootOverride,
    String? distDirOverride,
    String? versionOverride,
  }) async {
    final root = findProjectRoot(overrideRoot: projectRootOverride);
    if (root == null) {
      return (
        success: false,
        message: tr.raizProjetoNaoEncontradaExtensao,
        chromeZipPath: null,
        edgeZipPath: null,
        version: '',
      );
    }
    final srcDir = Directory('$root/chronos_extension');
    if (!srcDir.existsSync() || !File('${srcDir.path}/manifest.json').existsSync()) {
      return (
        success: false,
        message: tr.diretorioExtensaoNaoEncontrado(srcDir.path),
        chromeZipPath: null,
        edgeZipPath: null,
        version: '',
      );
    }

    final targetVersion = versionOverride ?? appVersion;
    final dist = Directory(distDirOverride ?? '$root/dist');
    await dist.create(recursive: true);

    final stageDir = await Directory.systemTemp.createTemp('chronos_store_pkg_');
    try {
      // Copy extension files
      for (final entity in srcDir.listSync(recursive: true)) {
        final rel = entity.path.substring(srcDir.path.length + 1);
        if (rel.startsWith('.git') || rel.endsWith('.DS_Store') || rel.endsWith('~')) continue;
        if (rel == 'README.md' ||
            rel.endsWith('.pem') ||
            rel.endsWith('.crx') ||
            rel.endsWith('.zip') ||
            rel == 'update.xml') {
          continue;
        }
        final targetPath = '${stageDir.path}/$rel';
        if (entity is Directory) {
          await Directory(targetPath).create(recursive: true);
        } else if (entity is File) {
          await File(targetPath).parent.create(recursive: true);
          await entity.copy(targetPath);
        }
      }

      // Transform manifest.json: remove key and update_url, align version
      final manifestFile = File('${stageDir.path}/manifest.json');
      if (manifestFile.existsSync()) {
        try {
          final decoded = jsonDecode(await manifestFile.readAsString());
          if (decoded is Map<String, dynamic>) {
            decoded['version'] = targetVersion;
            decoded.remove('key');
            decoded.remove('update_url');
            await manifestFile.writeAsString('${const JsonEncoder.withIndent('  ').convert(decoded)}\n');
          }
        } catch (_) {}
      }

      final chromeZip = File('${dist.path}/chronos-chrome-web-store-$targetVersion.zip');
      final edgeZip = File('${dist.path}/chronos-edge-addons-$targetVersion.zip');
      if (chromeZip.existsSync()) await chromeZip.delete();
      if (edgeZip.existsSync()) await edgeZip.delete();

      var zipped = false;
      try {
        final zRes = await Process.run('zip', ['-rq', '-X', chromeZip.path, '.'], workingDirectory: stageDir.path);
        if (zRes.exitCode == 0 && chromeZip.existsSync()) {
          zipped = true;
        }
      } catch (_) {}

      if (!zipped && Platform.isWindows) {
        try {
          final ps = await Process.run('powershell.exe', [
            '-NoProfile',
            '-NonInteractive',
            '-Command',
            'Compress-Archive -Path "${stageDir.path}\\*" -DestinationPath "${chromeZip.path}" -Force',
          ]);
          if (ps.exitCode == 0 && chromeZip.existsSync()) {
            zipped = true;
          }
        } catch (_) {}
      }

      if (!zipped || !chromeZip.existsSync()) {
        return (
          success: false,
          message: tr.falhaCompactarPacoteExtensao,
          chromeZipPath: null,
          edgeZipPath: null,
          version: targetVersion,
        );
      }

      await chromeZip.copy(edgeZip.path);

      return (
        success: true,
        message: tr.pacotesLojasGeradosComSucesso(targetVersion),
        chromeZipPath: chromeZip.path,
        edgeZipPath: edgeZip.path,
        version: targetVersion,
      );
    } finally {
      try {
        await stageDir.delete(recursive: true);
      } catch (_) {}
    }
  }
}
