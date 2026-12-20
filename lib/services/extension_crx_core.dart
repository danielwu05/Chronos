import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

/// Pure-Dart CRX3 packaging, manifest/service-worker staging, and validation
/// shared between the Chronos Flutter app (`ExtensionPackager`) and the CLI
/// builder (`tool/build_extension_crx.dart`).
///
/// Keep this file free of `dart:ui`, `package:flutter/`, and FFI imports so
/// standalone `dart run` tools can import it directly.
class ExtensionCrxCore {
  static const String defaultChromeExtensionId = 'jmbcpjljbgjabggbblfajojeahficjgi';

  /// Embedded public SubjectPublicKeyInfo (DER, base64) matching `chronos_extension.pem`.
  /// NEVER embed the private key here.
  static const String defaultChromeExtensionPublicKey =
      'MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAwJuzke4fKwBg7z03AieUN4fCqfASMnxtoVJom+afy2zidwNl8RSERvEGFaxMEv+CRvPDhhaciyT90jLGzVZpBXKb4eRaFb3Hmz7OMLVmsqaR3l4LxAmRZOiVSbPvMSAZX+rlePFOQ0OA1IYQLIIC1IW/IORcNKPJQv7Lhfr81A7k5GHybn304GUwMQWP7WcINwyp+UnU6vTfQggRpVgHgLmFZPo0fd+5WCLt7M4QOlezHwG9OzSUeafswL34VMWCvehduWiO0IXOPiQNbddskSp9fORnLQecdRDN/+LNW0l7Bsg3c6esfeiqInd1Zr7Z9Grqti0nob1l3zWkeWZbRQIDAQAB';

  /// Self-hosted update manifest served by `chronos_proxy` (see `local_api.rs`).
  static const String chromiumUpdateUrl = 'http://127.0.0.1:4545/extension/update.xml';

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

  static Uint8List sha256(Uint8List data) {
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
    return extensionIdFromSpkiSha256(sha256(der));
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

  /// Converts a pubspec-style app version (e.g. `1.3.0+6` or `2.0.0`) into a
  /// 4-part Chrome/Firefox extension version (`1.3.0.6` or `2.0.0.0`).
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

  static ({int major, int minor, int patch, int? rc, int? build}) _parseCrxAppVersion(
    String rawVersion,
  ) {
    final trimmed = rawVersion.trim();
    if (trimmed.isEmpty) {
      throw const FormatException('App version cannot be empty');
    }
    final match = RegExp(
      r'^([0-9]+)\.([0-9]+)\.([0-9]+)(?:-([^+]+))?(?:\+(.+))?$',
    ).firstMatch(trimmed);
    if (match == null) {
      throw FormatException(
        'Invalid app version "$rawVersion": expected MAJOR.MINOR.PATCH[-rc.<1..98>][+BUILD]',
      );
    }
    final major = int.tryParse(match.group(1)!);
    final minor = int.tryParse(match.group(2)!);
    final patch = int.tryParse(match.group(3)!);
    if (major == null ||
        minor == null ||
        patch == null ||
        major < 0 ||
        major > 65535 ||
        minor < 0 ||
        minor > 65535 ||
        patch < 0 ||
        patch > 65535) {
      throw FormatException(
        'Version segments in "$rawVersion" exceed Chrome extension limit of 0..65535',
      );
    }

    int? rc;
    final pre = match.group(4);
    if (pre != null) {
      final rcMatch = RegExp(r'^rc\.([1-9][0-9]?)$').firstMatch(pre);
      if (rcMatch == null) {
        throw FormatException(
          'Invalid pre-release tag "-$pre" in "$rawVersion": only -rc.<1..98> is supported',
        );
      }
      final parsedRc = int.parse(rcMatch.group(1)!);
      if (parsedRc < 1 || parsedRc > 98) {
        throw FormatException(
          'Invalid RC number $parsedRc in "$rawVersion": expected 1..98',
        );
      }
      rc = parsedRc;
    }

    int? build;
    final buildStr = match.group(5);
    if (buildStr != null) {
      build = int.tryParse(buildStr);
      if (build == null || build < 0) {
        throw FormatException('Invalid build number "$buildStr" in "$rawVersion"');
      }
      if (build > 65535) {
        throw FormatException(
          'Build number $build in "$rawVersion" exceeds Chrome extension limit of 65535',
        );
      }
    }

    return (major: major, minor: minor, patch: patch, rc: rc, build: build);
  }

  /// Derives a strictly increasing 4-part Chrome CRX extension version for Linux
  /// releases (`1.3.1-rc.1 < 1.3.1-rc.2 < 1.3.1 < 1.3.2-rc.1`) that stays above
  /// legacy local-bumped versions (`build*100 + rc` for RC, `build*100 + 99` for final).
  /// When [rawVersion] omits `+BUILD` and [rootDir]/`pubspec.yaml` matches `MAJOR.MINOR.PATCH`,
  /// its `+BUILD` is combined with [rawVersion]'s `-rc.N` / final status.
  static String crxExtensionVersionFromAppVersion(
    String rawVersion, {
    String? rootDir,
  }) {
    final parsed = _parseCrxAppVersion(rawVersion);
    int? buildNum = parsed.build;
    if (buildNum == null && rootDir != null) {
      final pubVer = readPubspecVersion(rootDir);
      if (pubVer != null) {
        try {
          final pubParsed = _parseCrxAppVersion(pubVer);
          if (pubParsed.major == parsed.major &&
              pubParsed.minor == parsed.minor &&
              pubParsed.patch == parsed.patch &&
              pubParsed.build != null) {
            buildNum = pubParsed.build;
          }
        } catch (_) {}
      }
    }

    final effectiveBuild = buildNum ?? 0;
    final suffix = parsed.rc ?? 99;
    final fourth = effectiveBuild * 100 + suffix;
    if (fourth > 65535) {
      throw FormatException(
        'Derived CRX version part $fourth (build=$effectiveBuild, suffix=$suffix) in "$rawVersion" '
        'exceeds Chrome extension limit of 65535',
      );
    }
    return '${parsed.major}.${parsed.minor}.${parsed.patch}.$fourth';
  }

  /// Compares app release versions (`1.3.0-rc.1 < 1.3.0-rc.2 < 1.3.0 < 1.3.1-rc.1`),
  /// ignoring `+build` metadata per SemVer.
  static int compareAppVersions(String a, String b) {
    ({List<int> nums, List<String>? pre}) parse(String raw) {
      final noBuild = raw.trim().split('+').first.trim();
      final dashIdx = noBuild.indexOf('-');
      final main = dashIdx >= 0 ? noBuild.substring(0, dashIdx) : noBuild;
      final pre = dashIdx >= 0 ? noBuild.substring(dashIdx + 1) : null;
      final nums = main.split('.').map((s) => int.tryParse(s.trim()) ?? 0).toList();
      final preParts = (pre != null && pre.isNotEmpty) ? pre.split('.') : null;
      return (nums: nums, pre: preParts);
    }

    final pa = parse(a);
    final pb = parse(b);
    final len = pa.nums.length > pb.nums.length ? pa.nums.length : pb.nums.length;
    for (int i = 0; i < len; i++) {
      final va = i < pa.nums.length ? pa.nums[i] : 0;
      final vb = i < pb.nums.length ? pb.nums[i] : 0;
      if (va != vb) return va.compareTo(vb);
    }
    if (pa.pre == null && pb.pre == null) return 0;
    if (pa.pre == null) return 1;
    if (pb.pre == null) return -1;
    final preLen = pa.pre!.length > pb.pre!.length ? pa.pre!.length : pb.pre!.length;
    for (int i = 0; i < preLen; i++) {
      if (i >= pa.pre!.length) return -1;
      if (i >= pb.pre!.length) return 1;
      final sa = pa.pre![i];
      final sb = pb.pre![i];
      final na = int.tryParse(sa);
      final nb = int.tryParse(sb);
      if (na != null && nb != null) {
        if (na != nb) return na.compareTo(nb);
      } else {
        final cmp = sa.compareTo(sb);
        if (cmp != 0) return cmp;
      }
    }
    return 0;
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

  static String? resolveDerivedAppExtensionVersion({
    String? rootDir,
    String? appVersionOverride,
    required String currentAppVersion,
  }) {
    final override = appVersionOverride?.trim();
    if (override != null && override.isNotEmpty) {
      if (!override.endsWith('-dev')) {
        return extensionVersionFromAppVersion(override);
      }
      final pubVer = readPubspecVersion(rootDir);
      return pubVer != null ? extensionVersionFromAppVersion(pubVer) : null;
    }
    if (!currentAppVersion.endsWith('-dev') && currentAppVersion != '0.0.0-dev') {
      final pubVer = readPubspecVersion(rootDir);
      if (pubVer != null && !currentAppVersion.contains('+') && pubVer.startsWith('$currentAppVersion+')) {
        return extensionVersionFromAppVersion(pubVer);
      }
      return extensionVersionFromAppVersion(currentAppVersion);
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

  static ({int value, int nextOffset}) _readVarint(Uint8List bytes, int offset) {
    int result = 0;
    int shift = 0;
    int i = offset;
    while (i < bytes.length && shift < 64) {
      final b = bytes[i++];
      result |= (b & 0x7f) << shift;
      if ((b & 0x80) == 0) {
        return (value: result, nextOffset: i);
      }
      shift += 7;
    }
    throw const FormatException('Truncated or invalid protobuf varint');
  }

  static Map<int, List<Uint8List>> _parseProtobufLengthFields(Uint8List bytes) {
    final out = <int, List<Uint8List>>{};
    int offset = 0;
    while (offset < bytes.length) {
      final tagRes = _readVarint(bytes, offset);
      offset = tagRes.nextOffset;
      final fieldNum = tagRes.value >>> 3;
      final wireType = tagRes.value & 0x07;
      if (fieldNum == 0) {
        throw const FormatException('Invalid protobuf field number 0');
      }
      if (wireType == 2) {
        final lenRes = _readVarint(bytes, offset);
        offset = lenRes.nextOffset;
        final len = lenRes.value;
        if (len < 0 || offset + len > bytes.length) {
          throw const FormatException('Protobuf length-delimited field exceeds buffer');
        }
        out.putIfAbsent(fieldNum, () => <Uint8List>[]).add(bytes.sublist(offset, offset + len));
        offset += len;
      } else if (wireType == 0) {
        offset = _readVarint(bytes, offset).nextOffset;
      } else if (wireType == 1) {
        if (offset + 8 > bytes.length) {
          throw const FormatException('Truncated 64-bit protobuf field');
        }
        offset += 8;
      } else if (wireType == 5) {
        if (offset + 4 > bytes.length) {
          throw const FormatException('Truncated 32-bit protobuf field');
        }
        offset += 4;
      } else {
        throw FormatException('Unsupported protobuf wire type $wireType');
      }
    }
    return out;
  }

  /// Reads and decodes `manifest.json` from raw ZIP archive bytes without shelling out.
  static Map<String, dynamic>? readManifestJsonFromZipBytes(Uint8List bytes) {
    try {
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
            return Map<String, dynamic>.from(decoded);
          }
          return null;
        }
        p += 46 + nameLen + extraLen + commentLen;
      }
    } catch (_) {}
    return null;
  }

  /// Reads `manifest.json` -> `version` from a `.zip` / `.xpi` file.
  static String? readZipManifestVersion(File zipFile) {
    if (!zipFile.existsSync()) return null;
    try {
      final manifest = readManifestJsonFromZipBytes(zipFile.readAsBytesSync());
      final v = manifest?['version']?.toString().trim();
      if (v != null && v.isNotEmpty) return v;
    } catch (_) {}
    return null;
  }

  /// Synchronously reads `manifest.json` -> `version` from a CRX3 file's ZIP payload.
  static String? readCrx3ManifestVersionSync(File crxFile) {
    if (!crxFile.existsSync()) return null;
    try {
      final bytes = crxFile.readAsBytesSync();
      if (bytes.length < 16 || ascii.decode(bytes.sublist(0, 4), allowInvalid: true) != 'Cr24') {
        return null;
      }
      final bd = ByteData.sublistView(bytes);
      if (bd.getUint32(4, Endian.little) != 3) return null;
      final headerLen = bd.getUint32(8, Endian.little);
      if (headerLen == 0 || 12 + headerLen >= bytes.length) return null;
      final manifest = readManifestJsonFromZipBytes(bytes.sublist(12 + headerLen));
      final v = manifest?['version']?.toString().trim();
      if (v != null && v.isNotEmpty) return v;
    } catch (_) {}
    return null;
  }

  static Future<void> copyExtensionDir(Directory src, Directory dst) async {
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
        await copyExtensionDir(entity, Directory('${dst.path}/$name'));
      } else if (entity is File) {
        await entity.copy('${dst.path}/$name');
      }
    }
  }

  static void copyExtensionDirSync(Directory src, Directory dst) {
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
        copyExtensionDirSync(entity, Directory('${dst.path}$sep$name'));
      } else if (entity is File) {
        entity.copySync('${dst.path}$sep$name');
      }
    }
  }

  /// Stages [srcChromeDir] into [dstStageDir], writing monotonic `version`,
  /// deterministic `key`, optional `update_url`, and version-scoped `sw_X_Y_Z_W.js`
  /// service worker so Chromium MV3 never executes a stale ScriptCache worker.
  static Future<Map<String, dynamic>> stageChromeExtensionDir({
    required Directory srcChromeDir,
    required Directory dstStageDir,
    required String buildVersion,
    required String publicKeyBase64,
    String? updateUrl = chromiumUpdateUrl,
  }) async {
    await copyExtensionDir(srcChromeDir, dstStageDir);

    final srcManifestRaw = await File('${srcChromeDir.path}/manifest.json').readAsString();
    final srcManifest = jsonDecode(srcManifestRaw) as Map<String, dynamic>;
    final buildManifest = Map<String, dynamic>.from(srcManifest)
      ..['version'] = buildVersion
      ..['key'] = publicKeyBase64;
    if (updateUrl != null && updateUrl.isNotEmpty) {
      buildManifest['update_url'] = updateUrl;
    } else {
      buildManifest.remove('update_url');
    }

    final bgFile = File('${dstStageDir.path}/background.js');
    if (bgFile.existsSync()) {
      final swName = 'sw_${buildVersion.replaceAll('.', '_')}.js';
      await bgFile.copy('${dstStageDir.path}/$swName');
      final bgMap = buildManifest['background'];
      if (bgMap is Map) {
        buildManifest['background'] = {
          ...Map<String, dynamic>.from(bgMap),
          'service_worker': swName,
        };
      }
    }
    final manifestStr = const JsonEncoder.withIndent('  ').convert(buildManifest);
    await File('${dstStageDir.path}/manifest.json').writeAsString('$manifestStr\n', flush: true);
    return buildManifest;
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

      final signedData = encodeProtoBytesField(1, crxId);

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

      final proof = BytesBuilder(copy: false)
        ..add(encodeProtoBytesField(1, spkiDer))
        ..add(encodeProtoBytesField(2, signature));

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

  /// Stages [srcChromeDir], zips it, and signs a CRX3 archive with [pemPath].
  /// If [expectedExtensionId] is non-null and the PEM key ID mismatches, throws
  /// [FormatException] before producing any output.
  static Future<({
    Uint8List crxBytes,
    String extensionId,
    String publicKeyBase64,
    String version,
    Map<String, dynamic> manifest,
  })> buildCrx3FromSourceDir({
    required Directory srcChromeDir,
    required String pemPath,
    required String buildVersion,
    String? updateUrl = chromiumUpdateUrl,
    String? expectedExtensionId,
  }) async {
    final pemFile = File(pemPath);
    if (!pemFile.existsSync()) {
      throw FileSystemException('PEM signing key not found', pemPath);
    }
    final publicKeyBase64 = extractPublicKeyBase64FromPem(await pemFile.readAsString());
    final keyId = extensionIdFromPublicKey(publicKeyBase64);
    if (expectedExtensionId != null && keyId != expectedExtensionId) {
      throw FormatException(
        'PEM key extension ID "$keyId" does not match expected "$expectedExtensionId"',
      );
    }
    if (!srcChromeDir.existsSync() || !File('${srcChromeDir.path}/manifest.json').existsSync()) {
      throw FileSystemException('Chrome extension manifest.json not found', srcChromeDir.path);
    }

    final stageTempDir = await Directory.systemTemp.createTemp('chronos_crx_build_');
    try {
      final chromeStageDir = Directory('${stageTempDir.path}/chrome');
      final manifest = await stageChromeExtensionDir(
        srcChromeDir: srcChromeDir,
        dstStageDir: chromeStageDir,
        buildVersion: buildVersion,
        publicKeyBase64: publicKeyBase64,
        updateUrl: updateUrl,
      );

      // Normalize mtimes + entry order + TZ=UTC so identical inputs yield identical ZIP & CRX3 bytes.
      final fixedTime = DateTime.utc(2020, 1, 1);
      final stagePrefix = '${chromeStageDir.path}/';
      final relFiles = <String>[];
      final entities = chromeStageDir.listSync(recursive: true);
      for (final e in entities) {
        if (e is File) {
          e.setLastModifiedSync(fixedTime);
          if (e.path.startsWith(stagePrefix)) {
            relFiles.add(e.path.substring(stagePrefix.length));
          }
        }
      }
      relFiles.sort();

      final tmpZip = File('${stageTempDir.path}/chronos_tmp.zip');
      final zipRes = await Process.run(
        'zip',
        ['-q', '-X', tmpZip.path, ...relFiles],
        workingDirectory: chromeStageDir.path,
        environment: const {'TZ': 'UTC'},
      );
      if (zipRes.exitCode != 0 || !tmpZip.existsSync()) {
        throw ProcessException(
          'zip',
          ['-rq', '-X'],
          'Failed zipping extension stage: ${zipRes.stderr}',
          zipRes.exitCode,
        );
      }

      final zipBytes = await tmpZip.readAsBytes();
      final crxOut = await buildCrx3Bytes(zipBytes: zipBytes, pemPath: pemPath);
      if (expectedExtensionId != null && crxOut.extensionId != expectedExtensionId) {
        throw FormatException(
          'Generated CRX3 ID "${crxOut.extensionId}" does not match expected "$expectedExtensionId"',
        );
      }
      return (
        crxBytes: crxOut.crxBytes,
        extensionId: crxOut.extensionId,
        publicKeyBase64: publicKeyBase64,
        version: buildVersion,
        manifest: manifest,
      );
    } finally {
      try {
        await stageTempDir.delete(recursive: true);
      } catch (_) {}
    }
  }

  static String _spkiDerToPem(Uint8List der) {
    final b64 = base64.encode(der);
    final buf = StringBuffer('-----BEGIN PUBLIC KEY-----\n');
    for (int i = 0; i < b64.length; i += 64) {
      final end = (i + 64 < b64.length) ? i + 64 : b64.length;
      buf.writeln(b64.substring(i, end));
    }
    buf.writeln('-----END PUBLIC KEY-----');
    return buf.toString();
  }

  /// Validates a prebuilt CRX3 binary: header magic/version, protobuf `crx_id`,
  /// RSA proof signature over `"CRX3 SignedData\x00" + le32(len) + signedData + zip`,
  /// and inner ZIP `manifest.json` (`version` and optional `key` matching [expectedExtensionId]).
  static Future<({
    bool valid,
    String? extensionId,
    String? version,
    String? publicKeyBase64,
    String? error,
  })> inspectAndValidateCrx3(
    Uint8List bytes, {
    required String expectedExtensionId,
  }) async {
    try {
      if (bytes.length < 16) {
        return (
          valid: false,
          extensionId: null,
          version: null,
          publicKeyBase64: null,
          error: 'CRX3 file is too small (${bytes.length} bytes)',
        );
      }
      if (ascii.decode(bytes.sublist(0, 4), allowInvalid: true) != 'Cr24') {
        return (
          valid: false,
          extensionId: null,
          version: null,
          publicKeyBase64: null,
          error: 'Invalid CRX3 magic header',
        );
      }
      final bd = ByteData.sublistView(bytes);
      final formatVer = bd.getUint32(4, Endian.little);
      if (formatVer != 3) {
        return (
          valid: false,
          extensionId: null,
          version: null,
          publicKeyBase64: null,
          error: 'Unsupported CRX version $formatVer (expected 3)',
        );
      }
      final headerLen = bd.getUint32(8, Endian.little);
      if (headerLen == 0 || 12 + headerLen >= bytes.length) {
        return (
          valid: false,
          extensionId: null,
          version: null,
          publicKeyBase64: null,
          error: 'Corrupted CRX3 header length ($headerLen)',
        );
      }

      final crxHeader = bytes.sublist(12, 12 + headerLen);
      final zipBytes = bytes.sublist(12 + headerLen);

      final hdrFields = _parseProtobufLengthFields(crxHeader);
      final signedHeaderList = hdrFields[10000];
      if (signedHeaderList == null || signedHeaderList.length != 1) {
        return (
          valid: false,
          extensionId: null,
          version: null,
          publicKeyBase64: null,
          error: 'Missing CRX3 signed_header_data',
        );
      }
      final signedData = signedHeaderList.first;
      final sdFields = _parseProtobufLengthFields(signedData);
      final crxIdList = sdFields[1];
      if (crxIdList == null || crxIdList.length != 1 || crxIdList.first.length != 16) {
        return (
          valid: false,
          extensionId: null,
          version: null,
          publicKeyBase64: null,
          error: 'Missing or invalid CRX3 crx_id',
        );
      }
      final headerId = extensionIdFromSpkiSha256(crxIdList.first);
      if (headerId != expectedExtensionId) {
        return (
          valid: false,
          extensionId: headerId,
          version: null,
          publicKeyBase64: null,
          error: 'CRX3 extension ID $headerId does not match expected $expectedExtensionId',
        );
      }

      final rsaProofs = hdrFields[2] ?? const <Uint8List>[];
      Uint8List? matchedPubDer;
      Uint8List? matchedSig;
      for (final proofBytes in rsaProofs) {
        final pFields = _parseProtobufLengthFields(proofBytes);
        final pubList = pFields[1];
        final sigList = pFields[2];
        if (pubList == null || pubList.isEmpty || sigList == null || sigList.isEmpty) {
          continue;
        }
        final pubDer = pubList.first;
        if (extensionIdFromPublicKeyDer(pubDer) == expectedExtensionId) {
          matchedPubDer = pubDer;
          matchedSig = sigList.first;
          break;
        }
      }
      if (matchedPubDer == null || matchedSig == null) {
        return (
          valid: false,
          extensionId: headerId,
          version: null,
          publicKeyBase64: null,
          error: 'CRX3 header has no RSA proof matching expected ID $expectedExtensionId',
        );
      }

      final tmpDir = await Directory.systemTemp.createTemp('chronos_crx3_verify_');
      try {
        final pubFile = File('${tmpDir.path}/pub.pem');
        final sigFile = File('${tmpDir.path}/sig.bin');
        final payloadFile = File('${tmpDir.path}/payload.bin');
        await pubFile.writeAsString(_spkiDerToPem(matchedPubDer), flush: true);
        await sigFile.writeAsBytes(matchedSig, flush: true);
        final payload = BytesBuilder(copy: false)
          ..add(ascii.encode('CRX3 SignedData'))
          ..addByte(0)
          ..add(uint32Le(signedData.length))
          ..add(signedData)
          ..add(zipBytes);
        await payloadFile.writeAsBytes(payload.toBytes(), flush: true);

        final verifyRes = await Process.run('openssl', [
          'dgst',
          '-sha256',
          '-verify',
          pubFile.path,
          '-signature',
          sigFile.path,
          payloadFile.path,
        ]);
        if (verifyRes.exitCode != 0) {
          return (
            valid: false,
            extensionId: headerId,
            version: null,
            publicKeyBase64: null,
            error: 'CRX3 RSA signature verification failed',
          );
        }
      } finally {
        try {
          await tmpDir.delete(recursive: true);
        } catch (_) {}
      }

      final manifest = readManifestJsonFromZipBytes(zipBytes);
      if (manifest == null) {
        return (
          valid: false,
          extensionId: headerId,
          version: null,
          publicKeyBase64: null,
          error: 'CRX3 ZIP payload has missing or unreadable manifest.json',
        );
      }
      final version = manifest['version']?.toString().trim() ?? '';
      if (!RegExp(r'^[0-9]+(\.[0-9]+){1,3}$').hasMatch(version)) {
        return (
          valid: false,
          extensionId: headerId,
          version: null,
          publicKeyBase64: null,
          error: 'CRX3 manifest.json has invalid version "$version"',
        );
      }
      final manifestKey = manifest['key']?.toString().trim() ?? '';
      if (manifestKey.isNotEmpty) {
        final manifestKeyId = extensionIdFromPublicKey(manifestKey);
        if (manifestKeyId != expectedExtensionId) {
          return (
            valid: false,
            extensionId: manifestKeyId,
            version: version,
            publicKeyBase64: null,
            error: 'CRX3 manifest key ID $manifestKeyId does not match expected $expectedExtensionId',
          );
        }
      }

      return (
        valid: true,
        extensionId: headerId,
        version: version,
        publicKeyBase64: base64.encode(matchedPubDer),
        error: null,
      );
    } catch (e) {
      return (
        valid: false,
        extensionId: null,
        version: null,
        publicKeyBase64: null,
        error: 'CRX3 validation error: $e',
      );
    }
  }
}
