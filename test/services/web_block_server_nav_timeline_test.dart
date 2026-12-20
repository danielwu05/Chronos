import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Future<({int statusCode, String? allowOrigin, String body})> _sendRequest(
  int port,
  String method,
  String path, {
  String? origin,
  Object? jsonBody,
}) async {
  final client = HttpClient();
  try {
    final req = await client.open(method, '127.0.0.1', port, path);
    if (origin != null) {
      req.headers.set('Origin', origin);
    }
    if (jsonBody != null) {
      req.headers.contentType = ContentType.json;
      req.write(jsonEncode(jsonBody));
    }
    final res = await req.close();
    final body = await utf8.decodeStream(res);
    return (
      statusCode: res.statusCode,
      allowOrigin: res.headers.value('access-control-allow-origin'),
      body: body,
    );
  } finally {
    client.close(force: true);
  }
}

void main() {
  late Directory tempDir;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  setUp(() async {
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    tempDir = Directory.systemTemp.createTempSync('chronos_nav_timeline_dart_');
    WebBlockServer.navTimelineDataDirForTest = tempDir.path;
    ChronosProfile.isDevOverride = true;
    await WebBlockServer.stop();
    final started = await WebBlockServer.start(port: 0, requireAuth: false);
    expect(started, isTrue);
  });

  tearDown(() async {
    ChronosProfile.isDevOverride = null;
    WebBlockServer.navTimelineDataDirForTest = null;
    HttpOverrides.global = prevOverrides;
    await WebBlockServer.stop();
    if (tempDir.existsSync()) {
      tempDir.deleteSync(recursive: true);
    }
  });

  test('(c) POST /api/debug/nav-timeline recusa origem de página (403) e responde 404 no release', () async {
    final port = WebBlockServer.port;
    const chromeOrigin = 'chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi';
    const firefoxOrigin = 'moz-extension://chronos-test-id';

    // Release: rota não existe (404)
    ChronosProfile.isDevOverride = false;
    final relRes = await _sendRequest(
      port,
      'POST',
      '/api/debug/nav-timeline',
      origin: chromeOrigin,
      jsonBody: {
        'events': [
          {'event': 'onBeforeNavigate', 'url': 'https://example.com', 'dtMs': 0}
        ],
      },
    );
    expect(relRes.statusCode, HttpStatus.notFound);
    expect(File('${tempDir.path}/nav_timeline.log').existsSync(), isFalse);

    // Dev: origem de página web é recusada (403)
    ChronosProfile.isDevOverride = true;
    for (final badOrigin in [
      'https://evil.example',
      'http://example.com',
      'null',
      'chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    ]) {
      final badRes = await _sendRequest(
        port,
        'POST',
        '/api/debug/nav-timeline',
        origin: badOrigin,
        jsonBody: {'events': []},
      );
      expect(badRes.statusCode, HttpStatus.forbidden, reason: 'Bad origin $badOrigin must return 403');
      expect(badRes.allowOrigin, isNull);
    }

    // Dev: GET não é aceito (405)
    final getRes = await _sendRequest(
      port,
      'GET',
      '/api/debug/nav-timeline',
      origin: chromeOrigin,
    );
    expect(getRes.statusCode, HttpStatus.methodNotAllowed);

    // Dev: origem de extensão é aceita (200) e grava nav_timeline.log
    final okChrome = await _sendRequest(
      port,
      'POST',
      '/api/debug/nav-timeline',
      origin: chromeOrigin,
      jsonBody: {
        'events': [
          {
            'navId': '42-1',
            't0': 1733260000000,
            'dtMs': 0,
            'tabId': 42,
            'url': 'https://example.com/a',
            'event': 'onBeforeNavigate',
          },
          {
            'navId': '42-1',
            't0': 1733260000000,
            'dtMs': 15,
            'tabId': 42,
            'url': 'https://example.com/a',
            'event': 'redirectToBlockPage',
            'path': 'onBeforeNavigate:verdict:rule',
          },
        ],
      },
    );
    expect(okChrome.statusCode, HttpStatus.ok);
    expect(okChrome.allowOrigin, chromeOrigin);

    final okFirefox = await _sendRequest(
      port,
      'POST',
      '/api/debug/nav-timeline',
      origin: firefoxOrigin,
      jsonBody: {
        'events': [
          {
            'navId': '43-1',
            't0': 1733260001000,
            'dtMs': 0,
            'tabId': 43,
            'url': 'https://reddit.com/',
            'event': 'onBeforeNavigate',
          },
        ],
      },
    );
    expect(okFirefox.statusCode, HttpStatus.ok);
    expect(okFirefox.allowOrigin, firefoxOrigin);

    final logFile = File('${tempDir.path}/nav_timeline.log');
    expect(logFile.existsSync(), isTrue);
    final content = logFile.readAsStringSync();
    expect(content, contains('onBeforeNavigate'));
    expect(content, contains('redirectToBlockPage'));
    expect(content, contains('https://example.com/a'));
    expect(content, contains('https://reddit.com/'));
  });

  test('(d) nav_timeline.log gira para nav_timeline.log.1 ao passar de 256 KB', () async {
    final port = WebBlockServer.port;
    const maxBytes = 256 * 1024;
    const chromeOrigin = 'chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi';

    final logFile = File('${tempDir.path}/nav_timeline.log');
    final rotatedFile = File('${tempDir.path}/nav_timeline.log.1');
    final padding = 'x' * 180;

    // Envia ~300 KB em lotes de 50 eventos
    for (var batch = 0; batch < 26; batch++) {
      final events = List.generate(50, (i) {
        final seq = batch * 50 + i;
        return {
          'navId': 'rot-$seq',
          't0': 1733260000000 + seq,
          'dtMs': 12,
          'tabId': 7,
          'url': 'https://example.com/item/$seq/$padding',
          'event': 'chronosFetch_attempt',
          'port': 5545,
          'ok': true,
        };
      });
      final res = await _sendRequest(
        port,
        'POST',
        '/api/debug/nav-timeline',
        origin: chromeOrigin,
        jsonBody: {'events': events},
      );
      expect(res.statusCode, HttpStatus.ok);
    }

    expect(rotatedFile.existsSync(), isTrue, reason: 'esperado nav_timeline.log.1 após passar de 256 KB');
    expect(logFile.existsSync(), isTrue);
    final activeLen = logFile.lengthSync();
    final rotatedLen = rotatedFile.lengthSync();
    expect(rotatedLen, greaterThan(0));
    expect(rotatedLen, lessThanOrEqualTo(maxBytes));
    expect(activeLen, lessThanOrEqualTo(maxBytes));
    expect(logFile.readAsStringSync(), contains('rot-1299'));
  });
}
