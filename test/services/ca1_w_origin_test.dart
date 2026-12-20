// CA-1 W: como no Rust (local_api.rs:212 route_requires_origin), as rotas que liberam tempo exigem Origin confiável no desktop.
import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late HttpClient client;
  HttpOverrides? prev;
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));
  setUp(() {
    prev = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
  });
  tearDown(() async {
    client.close(force: true);
    HttpOverrides.global = prev;
    await WebBlockServer.stop();
  });

  Future<int> post(String url, {String? origin}) async {
    final req = await client.postUrl(Uri.parse(url));
    req.headers.contentType = ContentType.json;
    if (origin != null) req.headers.set('Origin', origin);
    req.write(jsonEncode({'entityId': 'youtube.com'}));
    final r = await req.close();
    await r.drain<void>();
    return r.statusCode;
  }

  const sensitive = ['/api/emergency-token', '/api/breath/start', '/api/breath/complete', '/api/breath/give-up', '/api/token/use'];

  test('ca1_w_1: desktop — sem Origin → 403 nas rotas que liberam tempo', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false, isAndroidOverride: false), isTrue);
    final base = 'http://127.0.0.1:${WebBlockServer.port}';
    for (final p in sensitive) {
      expect(await post('$base$p'), 403, reason: p);
    }
  });

  test('ca1_w_2: desktop — Origin da própria página continua passando do filtro de origem', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false, isAndroidOverride: false), isTrue);
    final base = 'http://127.0.0.1:${WebBlockServer.port}';
    for (final p in sensitive) {
      expect(await post('$base$p', origin: base), isNot(403), reason: p);
    }
  });

  test('ca1_w_3: rota comum (/api/check) sem Origin continua 200 (não quebra clientes antigos)', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false, isAndroidOverride: false), isTrue);
    final base = 'http://127.0.0.1:${WebBlockServer.port}';
    final r = await (await client.getUrl(Uri.parse('$base/api/ping'))).close();
    await r.drain<void>();
    expect(r.statusCode, 200);
  });
}
