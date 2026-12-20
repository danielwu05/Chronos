// BP-6-W: a /blocked servida pelo Dart (Windows) registra a tentativa e mostra "Você tentou abrir … N× hoje",
// como a do Rust (Linux, local_api.rs:3497-3512).
import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _AttemptsFake extends FakeRustLibApi {
  final recorded = <String>[];
  int count = 0;
  @override
  Future<bool> crateApiSimpleRecordOpenAttempt({required String entity, required String ruleId, required String kind}) async {
    recorded.add('$ruleId|$kind|$entity');
    count++;
    return true;
  }

  @override
  Future<PlatformInt64> crateApiSimpleGetTodayAttemptsCount({required String ruleIdOrEntity}) async =>
      PlatformInt64Util.from(ruleIdOrEntity == 'youtube.com' ? count : 0);
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late _AttemptsFake fake;
  late HttpClient client;
  HttpOverrides? prev;
  setUpAll(() {
    fake = _AttemptsFake();
    RustLib.initMock(api: fake);
  });
  setUp(() {
    prev = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
    fake.recorded.clear();
    fake.count = 0;
  });
  tearDown(() async {
    client.close(force: true);
    HttpOverrides.global = prev;
    await WebBlockServer.stop();
  });

  Future<String> get(String url) async {
    final r = await (await client.getUrl(Uri.parse(url))).close();
    return utf8.decodeStream(r);
  }

  test('bp6_w_1: /blocked registra a tentativa (kind blocked) e mostra o contador', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false, isAndroidOverride: false), isTrue);
    final base = 'http://127.0.0.1:${WebBlockServer.port}';
    final html = await get('$base/blocked?entity=youtube.com&url=https%3A%2F%2Fyoutube.com%2Fwatch');
    expect(fake.recorded, hasLength(1));
    expect(fake.recorded.single, startsWith('youtube.com|blocked|'));
    expect(html, contains('Tentativas hoje'));
    expect(html, contains('1× hoje'));
    final html2 = await get('$base/blocked?entity=youtube.com&url=https%3A%2F%2Fyoutube.com%2Fwatch');
    expect(html2, contains('2× hoje'));
  });

  test('bp6_w_2: sem regra (filtro adulto / sem entidade) não registra nem mostra contador', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false, isAndroidOverride: false), isTrue);
    final base = 'http://127.0.0.1:${WebBlockServer.port}';
    final html = await get('$base/blocked?entity=adult_filter&url=https%3A%2F%2Fexample.org');
    expect(fake.recorded, isEmpty);
    expect(html, isNot(contains('Tentativas hoje')));
  });
}
