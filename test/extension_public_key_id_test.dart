import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/extension_packager.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('SEC-1 Rodada 2 - extensionIdFromPublicKey', () {
    test('Test 1: deriva ID deterministico da chave publica, aceita vetor conhecido e rejeita entrada invalida', () {
      // 1) Chave de chronos_extension.pem -> jmbcpjljbgjabggbblfajojeahficjgi
      final pemFile = File('chronos_extension.pem');
      expect(pemFile.existsSync(), isTrue, reason: 'chronos_extension.pem precisa estar presente no checkout');
      final spkiB64 = ExtensionPackager.extractPublicKeyBase64FromPem(pemFile.readAsStringSync());
      expect(spkiB64, equals(ExtensionPackager.defaultChromeExtensionPublicKey));
      expect(
        ExtensionPackager.extensionIdFromPublicKey(spkiB64),
        equals(ExtensionPackager.defaultChromeExtensionId),
      );
      expect(
        ExtensionPackager.extensionIdFromPublicKey(ExtensionPackager.defaultChromeExtensionPublicKey),
        equals('jmbcpjljbgjabggbblfajojeahficjgi'),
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
