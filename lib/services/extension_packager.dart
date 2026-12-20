import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/foundation.dart' show debugPrint;
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'app_version.dart';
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
  static const String defaultChromeExtensionId = 'jmbcpjljbgjabggbblfajojeahficjgi';

  /// Embedded public SubjectPublicKeyInfo (DER, base64) matching `chronos_extension.pem`.
  /// NEVER embed the private key here.
  static const String defaultChromeExtensionPublicKey =
      'MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAwJuzke4fKwBg7z03AieUN4fCqfASMnxtoVJom+afy2zidwNl8RSERvEGFaxMEv+CRvPDhhaciyT90jLGzVZpBXKb4eRaFb3Hmz7OMLVmsqaR3l4LxAmRZOiVSbPvMSAZX+rlePFOQ0OA1IYQLIIC1IW/IORcNKPJQv7Lhfr81A7k5GHybn304GUwMQWP7WcINwyp+UnU6vTfQggRpVgHgLmFZPo0fd+5WCLt7M4QOlezHwG9OzSUeafswL34VMWCvehduWiO0IXOPiQNbddskSp9fORnLQecdRDN/+LNW0l7Bsg3c6esfeiqInd1Zr7Z9Grqti0nob1l3zWkeWZbRQIDAQAB';

  /// Bump whenever the packaging output changes without extension source changes.
  static const int packagingFormat = 3;

  /// Self-hosted update manifest served by `chronos_proxy` (see `local_api.rs`).
  static const String chromiumUpdateUrl = 'http://127.0.0.1:4545/extension/update.xml';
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
  static String extensionIdFromSpkiSha256(Uint8List sha256Digest) {
    final buf = StringBuffer();
    for (int i = 0; i < 16 && i < sha256Digest.length; i++) {
      final b = sha256Digest[i];
      buf.writeCharCode(0x61 + ((b >> 4) & 0x0f));
      buf.writeCharCode(0x61 + (b & 0x0f));
    }
    return buf.toString();
  }

  static bool isValidChromeExtensionId(String id) =>
      RegExp(r'^[a-p]{32}$').hasMatch(id.trim().toLowerCase());

  static Uint8List _sha256(Uint8List data) {
    const k = <int>[
      0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
      0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
      0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
      0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
      0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
      0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
      0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
      0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    final h = Uint32List.fromList([
      0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
      0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ]);
    int rotr(int x, int n) => ((x >>> n) | (x << (32 - n))) & 0xffffffff;

    final bitLen = data.length * 8;
    final paddedLen = ((data.length + 9 + 63) ~/ 64) * 64;
    final padded = Uint8List(paddedLen);
    padded.setAll(0, data);
    padded[data.length] = 0x80;
    final bd = ByteData.sublistView(padded);
    bd.setUint32(paddedLen - 8, (bitLen ~/ 0x100000000) & 0xffffffff, Endian.big);
    bd.setUint32(paddedLen - 4, bitLen & 0xffffffff, Endian.big);

    final w = Uint32List(64);
    for (int offset = 0; offset < paddedLen; offset += 64) {
      for (int i = 0; i < 16; i++) {
        w[i] = bd.getUint32(offset + i * 4, Endian.big);
      }
      for (int i = 16; i < 64; i++) {
        final s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
        final s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
        w[i] = (w[i - 16] + s0 + w[i - 7] + s1) & 0xffffffff;
      }
      var a = h[0], b = h[1], c = h[2], d = h[3];
      var e = h[4], f = h[5], g = h[6], hh = h[7];
      for (int i = 0; i < 64; i++) {
        final s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
        final ch = (e & f) ^ ((~e & 0xffffffff) & g);
        final temp1 = (hh + s1 + ch + k[i] + w[i]) & 0xffffffff;
        final s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
        final maj = (a & b) ^ (a & c) ^ (b & c);
        final temp2 = (s0 + maj) & 0xffffffff;
        hh = g;
        g = f;
        f = e;
        e = (d + temp1) & 0xffffffff;
        d = c;
        c = b;
        b = a;
        a = (temp1 + temp2) & 0xffffffff;
      }
      h[0] = (h[0] + a) & 0xffffffff;
      h[1] = (h[1] + b) & 0xffffffff;
      h[2] = (h[2] + c) & 0xffffffff;
      h[3] = (h[3] + d) & 0xffffffff;
      h[4] = (h[4] + e) & 0xffffffff;
      h[5] = (h[5] + f) & 0xffffffff;
      h[6] = (h[6] + g) & 0xffffffff;
      h[7] = (h[7] + hh) & 0xffffffff;
    }

    final out = Uint8List(32);
    final outBd = ByteData.sublistView(out);
    for (int i = 0; i < 8; i++) {
      outBd.setUint32(i * 4, h[i], Endian.big);
    }
    return out;
  }

  /// Derives the 32-char Chrome Extension ID from raw DER-encoded SubjectPublicKeyInfo bytes.
  static String extensionIdFromPublicKeyDer(Uint8List der) {
    if (der.isEmpty) {
      throw const FormatException('Public key DER cannot be empty');
    }
    return extensionIdFromSpkiSha256(_sha256(der));
  }

  /// Derives the 32-char Chrome Extension ID from a base64-encoded DER SubjectPublicKeyInfo string.
  static String extensionIdFromPublicKey(String publicKeyBase64) {
    final trimmed = publicKeyBase64.trim();
    if (trimmed.isEmpty) {
      throw const FormatException('Public key base64 cannot be empty');
    }
    final bytes = base64.decode(trimmed);
    if (bytes.isEmpty) {
      throw const FormatException('Decoded public key DER cannot be empty');
    }
    return extensionIdFromPublicKeyDer(Uint8List.fromList(bytes));
  }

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
    return extensionIdFromSpkiSha256(_sha256(utf16Le));
  }

  static ({int tag, int start, int contentStart, int contentLen, int end}) _readAsn1Tlv(
    Uint8List bytes,
    int offset,
  ) {
    if (offset >= bytes.length) {
      throw const FormatException('Unexpected end of ASN.1 DER');
    }
    final tag = bytes[offset];
    if (offset + 1 >= bytes.length) {
      throw const FormatException('Truncated ASN.1 length');
    }
    final lenByte = bytes[offset + 1];
    int contentLen;
    int headerLen;
    if ((lenByte & 0x80) == 0) {
      contentLen = lenByte;
      headerLen = 2;
    } else {
      final numBytes = lenByte & 0x7f;
      if (numBytes == 0 || numBytes > 4 || offset + 2 + numBytes > bytes.length) {
        throw const FormatException('Invalid ASN.1 length');
      }
      contentLen = 0;
      for (int i = 0; i < numBytes; i++) {
        contentLen = (contentLen << 8) | bytes[offset + 2 + i];
      }
      headerLen = 2 + numBytes;
    }
    final contentStart = offset + headerLen;
    final end = contentStart + contentLen;
    if (end > bytes.length) {
      throw const FormatException('ASN.1 TLV exceeds buffer');
    }
    return (
      tag: tag,
      start: offset,
      contentStart: contentStart,
      contentLen: contentLen,
      end: end,
    );
  }

  static Uint8List _encodeAsn1Tlv(int tag, Uint8List content) {
    final out = BytesBuilder(copy: false)..addByte(tag);
    final len = content.length;
    if (len < 0x80) {
      out.addByte(len);
    } else if (len <= 0xff) {
      out.addByte(0x81);
      out.addByte(len);
    } else if (len <= 0xffff) {
      out.addByte(0x82);
      out.addByte((len >> 8) & 0xff);
      out.addByte(len & 0xff);
    } else if (len <= 0xffffff) {
      out.addByte(0x83);
      out.addByte((len >> 16) & 0xff);
      out.addByte((len >> 8) & 0xff);
      out.addByte(len & 0xff);
    } else {
      out.addByte(0x84);
      out.addByte((len >> 24) & 0xff);
      out.addByte((len >> 16) & 0xff);
      out.addByte((len >> 8) & 0xff);
      out.addByte(len & 0xff);
    }
    out.add(content);
    return out.toBytes();
  }

  static Uint8List _rsaSpkiFromPkcs1PrivateKey(Uint8List pkcs1Bytes, Uint8List algIdTlv) {
    final seq = _readAsn1Tlv(pkcs1Bytes, 0);
    if (seq.tag != 0x30 || seq.end != pkcs1Bytes.length) {
      throw const FormatException('Invalid PKCS#1 RSAPrivateKey SEQUENCE');
    }
    final ver = _readAsn1Tlv(pkcs1Bytes, seq.contentStart);
    if (ver.tag != 0x02) {
      throw const FormatException('Invalid PKCS#1 RSAPrivateKey version');
    }
    final modulus = _readAsn1Tlv(pkcs1Bytes, ver.end);
    if (modulus.tag != 0x02) {
      throw const FormatException('Invalid PKCS#1 RSAPrivateKey modulus');
    }
    final exponent = _readAsn1Tlv(pkcs1Bytes, modulus.end);
    if (exponent.tag != 0x02) {
      throw const FormatException('Invalid PKCS#1 RSAPrivateKey publicExponent');
    }
    final rsaPubContent = (BytesBuilder(copy: false)
          ..add(pkcs1Bytes.sublist(modulus.start, modulus.end))
          ..add(pkcs1Bytes.sublist(exponent.start, exponent.end)))
        .toBytes();
    final rsaPubDer = _encodeAsn1Tlv(0x30, rsaPubContent);
    final bitStringContent = (BytesBuilder(copy: false)
          ..addByte(0x00)
          ..add(rsaPubDer))
        .toBytes();
    final bitString = _encodeAsn1Tlv(0x03, bitStringContent);
    final spkiContent = (BytesBuilder(copy: false)
          ..add(algIdTlv)
          ..add(bitString))
        .toBytes();
    return _encodeAsn1Tlv(0x30, spkiContent);
  }

  /// Extracts base64-encoded DER SubjectPublicKeyInfo from a PEM public or private RSA key.
  static String extractPublicKeyBase64FromPem(String pemContent) {
    final match = RegExp(
      r'-----BEGIN (PUBLIC KEY|PRIVATE KEY|RSA PRIVATE KEY)-----([\s\S]*?)-----END \1-----',
    ).firstMatch(pemContent);
    if (match == null) {
      throw const FormatException('No supported PEM key block found');
    }
    final label = match.group(1)!;
    final body = match.group(2)!.replaceAll(RegExp(r'\s+'), '');
    if (body.isEmpty) {
      throw const FormatException('Empty PEM key body');
    }
    final der = Uint8List.fromList(base64.decode(body));
    const rsaAlgId = <int>[
      0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00,
    ];
    if (label == 'PUBLIC KEY') {
      final seq = _readAsn1Tlv(der, 0);
      if (seq.tag != 0x30 || seq.end != der.length) {
        throw const FormatException('Invalid SubjectPublicKeyInfo DER');
      }
      return base64.encode(der);
    }
    if (label == 'RSA PRIVATE KEY') {
      return base64.encode(_rsaSpkiFromPkcs1PrivateKey(der, Uint8List.fromList(rsaAlgId)));
    }
    // PKCS#8 PrivateKeyInfo
    final top = _readAsn1Tlv(der, 0);
    if (top.tag != 0x30 || top.end != der.length) {
      throw const FormatException('Invalid PKCS#8 PrivateKeyInfo SEQUENCE');
    }
    final ver = _readAsn1Tlv(der, top.contentStart);
    if (ver.tag != 0x02) {
      throw const FormatException('Invalid PKCS#8 version');
    }
    final algId = _readAsn1Tlv(der, ver.end);
    if (algId.tag != 0x30) {
      throw const FormatException('Invalid PKCS#8 AlgorithmIdentifier');
    }
    final algIdBytes = der.sublist(algId.start, algId.end);
    final privOctet = _readAsn1Tlv(der, algId.end);
    if (privOctet.tag != 0x04) {
      throw const FormatException('Invalid PKCS#8 privateKey OCTET STRING');
    }
    final pkcs1Bytes = Uint8List.fromList(der.sublist(privOctet.contentStart, privOctet.end));
    return base64.encode(_rsaSpkiFromPkcs1PrivateKey(pkcs1Bytes, Uint8List.fromList(algIdBytes)));
  }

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
  }) {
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
        if (id == defaultChromeExtensionId) {
          return (
            publicKeyBase64: pubB64,
            extensionId: id,
            validPemPath: f.path,
            pemExtensionId: id,
            warning: null,
          );
        }
        // Valid cached PEM generated locally on a machine without the master PEM.
        final msg = 'chronos_extension.pem em ${f.path} tem ID $id (esperado $defaultChromeExtensionId); '
            'usando chave pública embutida para pasta descompactada.';
        _logKeyFallback(msg, logSink);
        return (
          publicKeyBase64: defaultChromeExtensionPublicKey,
          extensionId: defaultChromeExtensionId,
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
      publicKeyBase64: defaultChromeExtensionPublicKey,
      extensionId: defaultChromeExtensionId,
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
  static String extensionVersionFromAppVersion(String rawVersion) {
    final trimmed = rawVersion.trim();
    if (trimmed.isEmpty) {
      throw const FormatException('App version cannot be empty');
    }
    final plusIdx = trimmed.indexOf('+');
    final mainPart = (plusIdx >= 0 ? trimmed.substring(0, plusIdx) : trimmed)
        .split('-')
        .first
        .trim();
    final buildPart = plusIdx >= 0 ? trimmed.substring(plusIdx + 1).trim() : '0';
    final baseSegments = mainPart.split('.');
    if (baseSegments.length != 3) {
      throw FormatException(
        'Invalid app version "$rawVersion": expected MAJOR.MINOR.PATCH[+BUILD]',
      );
    }
    final buildNum = int.tryParse(buildPart);
    if (buildNum == null || buildNum < 0) {
      throw FormatException('Invalid build number "$buildPart" in "$rawVersion"');
    }
    if (buildNum > 65535) {
      throw FormatException(
        'Build number $buildNum in "$rawVersion" exceeds Chrome extension limit of 65535',
      );
    }
    final nums = <int>[];
    for (final seg in baseSegments) {
      final n = int.tryParse(seg.trim());
      if (n == null || n < 0 || n > 65535) {
        throw FormatException(
          'Version segment "$seg" in "$rawVersion" exceeds Chrome extension limit of 0..65535',
        );
      }
      nums.add(n);
    }
    nums.add(buildNum);
    return nums.join('.');
  }

  /// Reads the `version:` field from `<rootDir>/pubspec.yaml`, if present.
  static String? readPubspecVersion(String? rootDir) {
    if (rootDir == null || rootDir.isEmpty) return null;
    final pubspec = File('$rootDir/pubspec.yaml');
    if (!pubspec.existsSync()) return null;
    try {
      final content = pubspec.readAsStringSync();
      final m = RegExp(r'^version:\s*([^\s#]+)', multiLine: true).firstMatch(content);
      return m?.group(1)?.trim();
    } catch (_) {
      return null;
    }
  }

  static String? _resolveDerivedAppExtensionVersion({
    String? rootDir,
    String? appVersionOverride,
  }) {
    final override = appVersionOverride?.trim();
    if (override != null && override.isNotEmpty) {
      if (!override.endsWith('-dev')) {
        return extensionVersionFromAppVersion(override);
      }
      final pubVer = readPubspecVersion(rootDir);
      return pubVer != null ? extensionVersionFromAppVersion(pubVer) : null;
    }
    if (!appVersion.endsWith('-dev') && appVersion != '0.0.0-dev') {
      final pubVer = readPubspecVersion(rootDir);
      if (pubVer != null && !appVersion.contains('+') && pubVer.startsWith('$appVersion+')) {
        return extensionVersionFromAppVersion(pubVer);
      }
      return extensionVersionFromAppVersion(appVersion);
    }
    final pubVer = readPubspecVersion(rootDir);
    return pubVer != null ? extensionVersionFromAppVersion(pubVer) : null;
  }

  /// Compares dotted semantic versions like `1.1.0` vs `1.0.2`.
  static int compareVersions(String a, String b) {
    final pa = a.split('.').map((s) => int.tryParse(s.trim()) ?? 0).toList();
    final pb = b.split('.').map((s) => int.tryParse(s.trim()) ?? 0).toList();
    final len = pa.length > pb.length ? pa.length : pb.length;
    for (int i = 0; i < len; i++) {
      final va = i < pa.length ? pa[i] : 0;
      final vb = i < pb.length ? pb[i] : 0;
      if (va != vb) return va.compareTo(vb);
    }
    return 0;
  }

  static String bumpPatchVersion(String v) {
    final parts = v.split('.').map((s) => int.tryParse(s.trim()) ?? 0).toList();
    while (parts.length < 3) {
      parts.add(0);
    }
    if (parts.length >= 4) {
      if (parts[3] < 65535) {
        parts[3] = parts[3] + 1;
      } else {
        parts[2] = parts[2] + 1;
        parts[3] = 0;
      }
      return parts.sublist(0, 4).join('.');
    }
    parts[2] = parts[2] + 1;
    return parts.sublist(0, 3).join('.');
  }

  /// Encodes an unsigned protobuf varint cleanly.
  static Uint8List encodeVarint(int value) {
    final out = BytesBuilder(copy: false);
    var v = value;
    do {
      int byte = v & 0x7f;
      v >>>= 7;
      if (v != 0) byte |= 0x80;
      out.addByte(byte);
    } while (v != 0);
    return out.toBytes();
  }

  static Uint8List encodeProtoBytesField(int fieldNumber, Uint8List payload) {
    final out = BytesBuilder(copy: false);
    out.add(encodeVarint((fieldNumber << 3) | 2));
    out.add(encodeVarint(payload.length));
    out.add(payload);
    return out.toBytes();
  }

  static Uint8List uint32Le(int value) {
    final bd = ByteData(4)..setUint32(0, value, Endian.little);
    return bd.buffer.asUint8List();
  }

  /// Builds a Chrome-spec CRX3 archive from [zipBytes] signed with RSA [pemPath].
  static Future<({Uint8List crxBytes, String extensionId})> buildCrx3Bytes({
    required Uint8List zipBytes,
    required String pemPath,
  }) async {
    final tmpDir = await Directory.systemTemp.createTemp('chronos_crx3_');
    try {
      final spkiFile = File('${tmpDir.path}/pub.der');
      final pubRes = await Process.run('openssl', [
        'pkey',
        '-in',
        pemPath,
        '-pubout',
        '-outform',
        'DER',
        '-out',
        spkiFile.path,
      ]);
      if (pubRes.exitCode != 0 || !spkiFile.existsSync()) {
        throw ProcessException(
          'openssl',
          ['pkey', '-pubout'],
          'Failed extracting SPKI DER: ${pubRes.stderr}',
          pubRes.exitCode,
        );
      }
      final spkiDer = await spkiFile.readAsBytes();

      final dgstFile = File('${tmpDir.path}/spki.sha256');
      final hashRes = await Process.run('openssl', [
        'dgst',
        '-sha256',
        '-binary',
        '-out',
        dgstFile.path,
        spkiFile.path,
      ]);
      if (hashRes.exitCode != 0 || !dgstFile.existsSync()) {
        throw ProcessException(
          'openssl',
          ['dgst', '-sha256'],
          'Failed hashing SPKI DER: ${hashRes.stderr}',
          hashRes.exitCode,
        );
      }
      final spkiHash = await dgstFile.readAsBytes();
      final crxId = Uint8List.fromList(spkiHash.sublist(0, 16));
      final extensionId = extensionIdFromSpkiSha256(spkiHash);

      // SignedData { optional bytes crx_id = 1; }
      final signedData = encodeProtoBytesField(1, crxId);

      // Sign `"CRX3 SignedData\x00" + le32(signedData.length) + signedData + zipBytes`
      final signInputFile = File('${tmpDir.path}/to_sign.bin');
      final signBuilder = BytesBuilder(copy: false)
        ..add(ascii.encode('CRX3 SignedData'))
        ..addByte(0)
        ..add(uint32Le(signedData.length))
        ..add(signedData)
        ..add(zipBytes);
      await signInputFile.writeAsBytes(signBuilder.toBytes(), flush: true);

      final sigFile = File('${tmpDir.path}/sig.bin');
      final signRes = await Process.run('openssl', [
        'dgst',
        '-sha256',
        '-sign',
        pemPath,
        '-out',
        sigFile.path,
        signInputFile.path,
      ]);
      if (signRes.exitCode != 0 || !sigFile.existsSync()) {
        throw ProcessException(
          'openssl',
          ['dgst', '-sign'],
          'Failed signing CRX3 payload: ${signRes.stderr}',
          signRes.exitCode,
        );
      }
      final signature = await sigFile.readAsBytes();

      // AsymmetricKeyProof { public_key = 1; signature = 2; }
      final proof = BytesBuilder(copy: false)
        ..add(encodeProtoBytesField(1, spkiDer))
        ..add(encodeProtoBytesField(2, signature));

      // CrxFileHeader { sha256_with_rsa = 2; signed_header_data = 10000; }
      final crxHeader = (BytesBuilder(copy: false)
            ..add(encodeProtoBytesField(2, proof.toBytes()))
            ..add(encodeProtoBytesField(10000, signedData)))
          .toBytes();

      final out = BytesBuilder(copy: false)
        ..add(ascii.encode('Cr24'))
        ..add(uint32Le(3))
        ..add(uint32Le(crxHeader.length))
        ..add(crxHeader)
        ..add(zipBytes);

      return (crxBytes: out.toBytes(), extensionId: extensionId);
    } finally {
      try {
        await tmpDir.delete(recursive: true);
      } catch (_) {}
    }
  }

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

  static Future<void> _copyExtensionDir(Directory src, Directory dst) async {
    if (dst.existsSync()) {
      await dst.delete(recursive: true);
    }
    await dst.create(recursive: true);
    for (final entity in src.listSync(recursive: false)) {
      final name = entity.uri.pathSegments.lastWhere((s) => s.isNotEmpty);
      if (name.startsWith('.') ||
          name.endsWith('.crx') ||
          name.endsWith('.xpi') ||
          name.endsWith('.pem')) {
        continue;
      }
      if (entity is Directory) {
        await _copyExtensionDir(entity, Directory('${dst.path}/$name'));
      } else if (entity is File) {
        await entity.copy('${dst.path}/$name');
      }
    }
  }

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
  static String? readXpiManifestVersion(File xpiFile) {
    if (!xpiFile.existsSync()) return null;
    try {
      final bytes = xpiFile.readAsBytesSync();
      if (bytes.length < 22 || bytes[0] != 0x50 || bytes[1] != 0x4B) return null;
      final bd = ByteData.sublistView(bytes);
      final searchStart = bytes.length > 65557 ? bytes.length - 65557 : 0;
      int eocd = -1;
      for (int i = bytes.length - 22; i >= searchStart; i--) {
        if (bytes[i] == 0x50 && bytes[i + 1] == 0x4B && bytes[i + 2] == 0x05 && bytes[i + 3] == 0x06) {
          eocd = i;
          break;
        }
      }
      if (eocd < 0) return null;
      final entries = bd.getUint16(eocd + 10, Endian.little);
      int p = bd.getUint32(eocd + 16, Endian.little);
      for (int idx = 0; idx < entries && p + 46 <= bytes.length; idx++) {
        if (bytes[p] != 0x50 || bytes[p + 1] != 0x4B || bytes[p + 2] != 0x01 || bytes[p + 3] != 0x02) {
          return null;
        }
        final method = bd.getUint16(p + 10, Endian.little);
        final compSize = bd.getUint32(p + 20, Endian.little);
        final nameLen = bd.getUint16(p + 28, Endian.little);
        final extraLen = bd.getUint16(p + 30, Endian.little);
        final commentLen = bd.getUint16(p + 32, Endian.little);
        final localOff = bd.getUint32(p + 42, Endian.little);
        if (p + 46 + nameLen > bytes.length) return null;
        final name = utf8.decode(bytes.sublist(p + 46, p + 46 + nameLen), allowMalformed: true);
        if (name == 'manifest.json') {
          if (localOff + 30 > bytes.length) return null;
          final lNameLen = bd.getUint16(localOff + 26, Endian.little);
          final lExtraLen = bd.getUint16(localOff + 28, Endian.little);
          final dataStart = localOff + 30 + lNameLen + lExtraLen;
          if (dataStart + compSize > bytes.length) return null;
          final compressed = bytes.sublist(dataStart, dataStart + compSize);
          final List<int> raw;
          if (method == 0) {
            raw = compressed;
          } else if (method == 8) {
            raw = ZLibDecoder(raw: true).convert(compressed);
          } else {
            return null;
          }
          final decoded = jsonDecode(utf8.decode(raw));
          if (decoded is Map) {
            final v = decoded['version']?.toString().trim();
            if (v != null && v.isNotEmpty) return v;
          }
          return null;
        }
        p += 46 + nameLen + extraLen + commentLen;
      }
    } catch (_) {}
    return null;
  }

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

  static void _copyExtensionDirSync(Directory src, Directory dst) {
    if (dst.existsSync()) {
      dst.deleteSync(recursive: true);
    }
    dst.createSync(recursive: true);
    for (final entity in src.listSync(recursive: false)) {
      final name = entity.uri.pathSegments.lastWhere((s) => s.isNotEmpty);
      if (name.startsWith('.') ||
          name.endsWith('.crx') ||
          name.endsWith('.xpi') ||
          name.endsWith('.pem')) {
        continue;
      }
      final sep = dst.path.contains(r'\') && !dst.path.startsWith('/') ? r'\' : '/';
      if (entity is Directory) {
        _copyExtensionDirSync(entity, Directory('${dst.path}$sep$name'));
      } else if (entity is File) {
        entity.copySync('${dst.path}$sep$name');
      }
    }
  }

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
        extensionId: defaultChromeExtensionId,
        caCertPath: caPac.caCertPath,
        pacPath: caPac.pacPath,
        message: tr.fonteExtensaoNaoEncontrada,
      );
    }

    // Resolve PEM signing key & public key cleanly (never crash if .pem is missing or corrupted).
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
      // Missing or corrupted PEM: generate a local RSA key for CRX3 signing while keeping
      // the embedded public key constant on the unpacked extension.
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
          extensionId: defaultChromeExtensionId,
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
        crxPublicKeyB64 = defaultChromeExtensionPublicKey;
      }
    }

    // Determine monotonic version across builds cleanly.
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
    // Packaging format is part of the digest: changing how packages are built (e.g. adding
    // manifest `update_url` or `key`) must also produce a new, higher version for browsers to pick up.
    var curDigest = '${_computeDirectoryDigest(srcChromeDir)}-f$packagingFormat';
    final srcFirefoxDir = root != null ? Directory('$root/chronos_extension_firefox') : null;
    var curFfDigest = (srcFirefoxDir != null && srcFirefoxDir.existsSync())
        ? _computeDirectoryDigest(srcFirefoxDir)
        : '';
    // An older release must never republish its (older) extension code over the package
    // a newer release built: browsers would "update" to the old code under a higher
    // version number and stay stuck there (it happened when the installer ran v1.1.1
    // before updating). Local dev builds (0.0.0-dev) always package their own sources.
    final builtBy = (meta['appVersion'] ?? '').toString();
    final olderRelease = !effectiveAppVersion.endsWith('-dev') &&
        builtBy.isNotEmpty &&
        !builtBy.endsWith('-dev') &&
        compareVersions(builtBy, effectiveAppVersion) > 0;
    if (olderRelease && lastDigest.isNotEmpty) {
      curDigest = lastDigest;
      curFfDigest = lastFfDigest;
    }

    final derivedExtVersion = _resolveDerivedAppExtensionVersion(
      rootDir: root,
      appVersionOverride: appVersionOverride,
    );
    String buildVersion = (!olderRelease &&
            derivedExtVersion != null &&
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
        unpackedHasValidKey = k.isNotEmpty && extensionIdFromPublicKey(k) == defaultChromeExtensionId;
      } catch (_) {}
    }

    final needCrxRebuild = forceRebuild ||
        lastDigest != curDigest ||
        (curFfDigest.isNotEmpty && lastFfDigest != curFfDigest) ||
        !guardCrxFile.existsSync() ||
        !userCrxFile.existsSync() ||
        !unpackedHasValidKey ||
        compareVersions(buildVersion, lastVersion) != 0;

    String resolvedId = (meta['extensionId'] ?? defaultChromeExtensionId).toString();
    if (!isValidChromeExtensionId(resolvedId)) {
      resolvedId = defaultChromeExtensionId;
    }
    final stageTempDir = await Directory.systemTemp.createTemp('chronos_pkg_stage_');
    try {
      if (needCrxRebuild) {
        await guardBuildDir.create(recursive: true);
        final chromeStageDir = Directory('${stageTempDir.path}/chrome');
        await _copyExtensionDir(srcChromeDir, chromeStageDir);

        // Write monotonic build version, deterministic key, and version-scoped service worker
        // so Chromium MV3 never executes an orphaned ScriptCache worker across upgrades.
        final buildManifest = Map<String, dynamic>.from(srcManifest)
          ..['version'] = buildVersion
          ..['key'] = crxPublicKeyB64
          // Chromium only uses the policy update URL for the first install; later update
          // checks use the manifest's `update_url` (without it, Chrome asks the Web Store,
          // which never knows this extension, so it would stay on its first version forever).
          ..['update_url'] = chromiumUpdateUrl;
        final bgFile = File('${chromeStageDir.path}/background.js');
        if (bgFile.existsSync()) {
          final swName = 'sw_${buildVersion.replaceAll('.', '_')}.js';
          await bgFile.copy('${chromeStageDir.path}/$swName');
          final bgMap = buildManifest['background'];
          if (bgMap is Map) {
            buildManifest['background'] = {
              ...Map<String, dynamic>.from(bgMap),
              'service_worker': swName,
            };
          }
        }
        final manifestStr = const JsonEncoder.withIndent('  ').convert(buildManifest);
        await File('${chromeStageDir.path}/manifest.json').writeAsString('$manifestStr\n', flush: true);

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

        if (resolvedId != defaultChromeExtensionId) {
          WebBlockServer.registerChromeExtensionId(
            resolvedId,
            dataDirOverride: chronosDataDir.path,
          );
        }

        final tmpGuardCrx = File('${guardCrxFile.path}.tmp.$pid.${DateTime.now().microsecondsSinceEpoch}');
        await tmpGuardCrx.writeAsBytes(crxOut.crxBytes, flush: true);
        await tmpGuardCrx.rename(guardCrxFile.path);

        final tmpUserCrx = File('${userCrxFile.path}.tmp.$pid.${DateTime.now().microsecondsSinceEpoch}');
        await tmpUserCrx.writeAsBytes(crxOut.crxBytes, flush: true);
        await tmpUserCrx.rename(userCrxFile.path);
        await Process.run('chmod', ['0644', guardCrxFile.path, userCrxFile.path]);

        if (root != null) {
          try {
            final rootCrx = File('$root/chronos_extension.crx');
            final tmpRootCrx = File('${rootCrx.path}.tmp.$pid.${DateTime.now().microsecondsSinceEpoch}');
            await tmpRootCrx.writeAsBytes(crxOut.crxBytes, flush: true);
            await tmpRootCrx.rename(rootCrx.path);
            await Process.run('chmod', ['0644', rootCrx.path]);
          } catch (_) {}
        }

        // Unpacked directory always uses the fixed public key constant (never a random CRX fallback key).
        if (crxPublicKeyB64 != keyInfo.publicKeyBase64) {
          final unpackedManifest = Map<String, dynamic>.from(buildManifest)
            ..['key'] = keyInfo.publicKeyBase64;
          await File('${chromeStageDir.path}/manifest.json').writeAsString(
            '${const JsonEncoder.withIndent('  ').convert(unpackedManifest)}\n',
            flush: true,
          );
        }

        // Update unpacked dir atomically-ish via per-call temp dir so parallel tests never race on delete/copy.
        final nextUnpacked = Directory('${chronosDataDir.path}/.extension_next_$pid');
        await _copyExtensionDir(chromeStageDir, nextUnpacked);
        final backupUnpacked = Directory('${chronosDataDir.path}/.extension_old_$pid');
        if (backupUnpacked.existsSync()) {
          try { await backupUnpacked.delete(recursive: true); } catch (_) {}
        }
        if (userUnpackedDir.existsSync()) {
          try { await userUnpackedDir.rename(backupUnpacked.path); } catch (_) {}
        }
        try {
          if (userUnpackedDir.existsSync()) {
            await userUnpackedDir.delete(recursive: true);
          }
          await nextUnpacked.rename(userUnpackedDir.path);
        } catch (_) {
          await _copyExtensionDir(chromeStageDir, userUnpackedDir);
        }
        if (backupUnpacked.existsSync()) {
          try { await backupUnpacked.delete(recursive: true); } catch (_) {}
        }
        _cleanupLegacyUnpackedDirs(
          home: home,
          dataDir: chronosDataDir.path,
          canonicalUnpackedDir: userUnpackedDir.path,
          isWindows: false,
        );

        final updateXml = '''<?xml version='1.0' encoding='UTF-8'?>
<gupdate xmlns='http://www.google.com/update2/response' protocol='2.0'>
  <app appid='$resolvedId'>
    <updatecheck codebase='file:///usr/local/share/chronos/chronos.crx' version='$buildVersion' />
  </app>
</gupdate>
''';
        await File('${chronosDataDir.path}/guard/update.xml').writeAsString(updateXml, flush: true);
        await File('${guardBuildDir.path}/update.xml').writeAsString(updateXml, flush: true);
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

          if (root != null) {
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
