import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/extension_packager.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('SEC-1 Rodada 2 - extensionIdFromPublicKey', () {
    test('Test 1: deriva ID deterministico da chave publica, aceita vetor conhecido e rejeita entrada invalida', () async {
      // 1) Chave publica embutida de producao -> jmbcpjljbgjabggbblfajojeahficjgi
      expect(
        ExtensionPackager.extensionIdFromPublicKey(ExtensionPackager.defaultChromeExtensionPublicKey),
        equals(ExtensionPackager.defaultChromeExtensionId),
      );
      expect(
        ExtensionPackager.extensionIdFromPublicKey(ExtensionPackager.defaultChromeExtensionPublicKey),
        equals('jmbcpjljbgjabggbblfajojeahficjgi'),
      );

      // 1b) Chave PEM efemera de teste injetada como chave fixa -> extrai SPKI e deriva ID deterministico
      final tmpDir = await Directory.systemTemp.createTemp('chronos_pubkey_id_');
      addTearDown(() async {
        ExtensionPackager.debugResetTestFixedKey();
        if (tmpDir.existsSync()) await tmpDir.delete(recursive: true);
      });
      final pemFile = File('${tmpDir.path}/test_key.pem');
      final gen = await Process.run('openssl', [
        'genpkey',
        '-algorithm',
        'RSA',
        '-pkeyopt',
        'rsa_keygen_bits:2048',
        '-out',
        pemFile.path,
      ]);
      expect(gen.exitCode, equals(0), reason: '${gen.stderr}');
      ExtensionPackager.debugSetTestFixedKeyFromPem(pemFile.path);
      final spkiB64 = ExtensionPackager.extractPublicKeyBase64FromPem(pemFile.readAsStringSync());
      expect(spkiB64, equals(ExtensionPackager.expectedChromeExtensionPublicKey));
      expect(
        ExtensionPackager.extensionIdFromPublicKey(spkiB64),
        equals(ExtensionPackager.expectedChromeExtensionId),
      );

      // 2) Vetor conhecido (SHA-256("abc") = ba7816bf8f01cfea414140de5dae2223...)
      //    Nibbles -> a..p = lkhibglpipabmpokebebeanofnkocccd
      final abcB64 = base64.encode(utf8.encode('abc'));
      expect(
        ExtensionPackager.extensionIdFromPublicKey(abcB64),
        equals('lkhibglpipabmpokebebeanofnkocccd'),
      );

      // 3) Chave vazia ou base64 invalido -> erro (FormatException), nunca retorna ID
      for (final invalid in ['', '   ', '!!!not-base64!!!', 'abc']) {
        expect(
          () => ExtensionPackager.extensionIdFromPublicKey(invalid),
          throwsA(isA<FormatException>()),
          reason: 'Entrada invalida "$invalid" deve falhar',
        );
      }
    });
  });
}
