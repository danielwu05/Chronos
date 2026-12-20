import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Future<({int statusCode, String body})> _sendRequest(
  int port,
  String method,
  String pathAndQuery,
) async {
  final client = HttpClient();
  try {
    final req = await client.open(
      method,
      '127.0.0.1',
      port,
      pathAndQuery,
    );
    final res = await req.close();
    final body = await utf8.decodeStream(res);
    return (statusCode: res.statusCode, body: body);
  } finally {
    client.close(force: true);
  }
}

void main() {
  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  group('EXT-REMOVE-W3 GET /extension/reinstall', () {
    late int port;
    late DateTime currentNow;
    late List<String> triggeredBrowsers;

    setUp(() async {
      currentNow = DateTime(2026, 12, 3, 18, 0, 0);
      triggeredBrowsers = <String>[];
      WebBlockServer.resetReinstallRateLimitForTest();
      WebBlockServer.reinstallNowForTest = () => currentNow;
      WebBlockServer.openReinstallForBrowserForTest = (family) async {
        triggeredBrowsers.add(family);
      };
      await WebBlockServer.stop();
      final started = await WebBlockServer.start(port: 0, requireAuth: true);
      expect(started, isTrue);
      port = WebBlockServer.port;
    });

    tearDown(() async {
      WebBlockServer.reinstallNowForTest = null;
      WebBlockServer.openReinstallForBrowserForTest = null;
      WebBlockServer.resetReinstallRateLimitForTest();
      await WebBlockServer.stop();
    });

    test('triggers openReinstallForBrowser once for valid family and rate-limits for 10s', () async {
      final r1 = await _sendRequest(port, 'GET', '/extension/reinstall?browser=edge');
      expect(r1.statusCode, HttpStatus.ok);
      expect(r1.body, contains('Reinstalando a extensão do Chronos no Microsoft Edge'));
      expect(triggeredBrowsers, ['edge']);

      // < 10 s: returns 200 page without triggering again.
      currentNow = currentNow.add(const Duration(seconds: 9));
      final r2 = await _sendRequest(port, 'GET', '/extension/reinstall?browser=edge');
      expect(r2.statusCode, HttpStatus.ok);
      expect(r2.body, contains('Reinstalando a extensão do Chronos no Microsoft Edge'));
      expect(triggeredBrowsers, ['edge']);

      // Different family within 10 s triggers independently.
      final rChrome = await _sendRequest(port, 'GET', '/extension/reinstall?browser=chrome');
      expect(rChrome.statusCode, HttpStatus.ok);
      expect(rChrome.body, contains('Google Chrome'));
      expect(triggeredBrowsers, ['edge', 'chrome']);

      // Exact 10 s boundary from first edge request: triggers again.
      currentNow = currentNow.add(const Duration(seconds: 1));
      final r3 = await _sendRequest(port, 'GET', '/extension/reinstall?browser=edge');
      expect(r3.statusCode, HttpStatus.ok);
      expect(triggeredBrowsers, ['edge', 'chrome', 'edge']);
    });

    test('returns 400 without triggering for empty, unknown, or injected browser param', () async {
      for (final query in [
        '/extension/reinstall',
        '/extension/reinstall?browser=',
        '/extension/reinstall?browser=foo',
        '/extension/reinstall?browser=edge;rm',
      ]) {
        final res = await _sendRequest(port, 'GET', query);
        expect(res.statusCode, HttpStatus.badRequest, reason: 'Failed for $query');
        expect(triggeredBrowsers, isEmpty);
      }
    });

    test('rejects non-GET methods without triggering', () async {
      final res = await _sendRequest(port, 'POST', '/extension/reinstall?browser=edge');
      expect(res.statusCode, isNot(HttpStatus.ok));
      expect(triggeredBrowsers, isEmpty);
    });
  });
}
