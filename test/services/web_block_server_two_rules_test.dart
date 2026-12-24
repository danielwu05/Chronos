import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

/// Duas regras para o mesmo site: a bloqueada vence; sem bloqueada, a que pede respiro; senão, a de
/// menor tempo restante. A ordem da lista (nome) não pode decidir.
class _FakeApi extends FakeRustLibApi {
  List<SiteStatusDto> sites = const [];

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async => sites;

  @override
  Future<ActionFeedback> crateApiSimpleCompleteBreathPrompt({
    required String entityId,
    String? entity,
  }) async =>
      const ActionFeedback(success: true, message: '');

  @override
  Future<List<WhitelistGroupDto>> crateApiSimpleGetAllWhitelistGroups() async => const [];
}

SiteStatusDto _rule(
  String id, {
  int remaining = 1800,
  bool blocked = false,
  int breath = 0,
  String pattern = 'example.org',
}) =>
    SiteStatusDto(
      entityId: id,
      displayName: 'Grupo-$id',
      targetType: 'SITE',
      pattern: pattern,
      dailyQuotaSeconds: 3600,
      consumedSeconds: 60,
      remainingSeconds: remaining,
      isBlocked: blocked,
      emergencyTokensRemaining: 3,
      isWeekend: false,
      breathSeconds: breath,
    );

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final api = _FakeApi();
  late HttpClient client;
  HttpOverrides? prev;

  setUpAll(() => RustLib.initMock(api: api));
  setUp(() async {
    prev = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
  });
  tearDown(() async {
    client.close(force: true);
    HttpOverrides.global = prev;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(clearToken: true, requireAuth: Platform.isAndroid);
    WebBlockServer.nowForTest = null;
    WebBlockServer.uptimeForTest = null;
    WebBlockServer.clearConnectedBrowsersForTest();
  });

  Future<String> get(String path) async {
    final req = await client.getUrl(Uri.parse('http://127.0.0.1:${WebBlockServer.port}$path'));
    final res = await req.close();
    expect(res.statusCode, HttpStatus.ok);
    return utf8.decoder.bind(res).join();
  }

  const url = 'https%3A%2F%2Fexample.org%2F';
  Future<Map<String, dynamic>> check() async =>
      jsonDecode(await get('/api/check?url=$url')) as Map<String, dynamic>;

  /// Confere o mesmo resultado nas duas ordens.
  Future<void> expectWinner(List<SiteStatusDto> rules, String id, {bool blocked = false}) async {
    for (final order in [rules, rules.reversed.toList()]) {
      api.sites = order;
      final r = await check();
      expect(r['entityId'], id, reason: order.map((s) => s.entityId).join(','));
      expect(r['blocked'], blocked);
    }
  }

  test('bloqueada vence a que ainda tem tempo', () async {
    await expectWinner([_rule('a'), _rule('b', remaining: 0, blocked: true)], 'b', blocked: true);
  });

  test('bloqueada vence a que pede respiro', () async {
    await expectWinner(
      [_rule('a', breath: 10), _rule('b', remaining: 0, blocked: true, breath: 10)],
      'b',
      blocked: true,
    );
  });

  test('sem bloqueada, a que pede respiro vence a de menor tempo', () async {
    await expectWinner([_rule('a', remaining: 60), _rule('b', breath: 10)], 'b');
    expect((await check())['requiresBreath'], isTrue);
  });

  test('sem bloqueio nem respiro, a de menor tempo restante', () async {
    await expectWinner([_rule('a', remaining: 900), _rule('b', remaining: 120), _rule('c')], 'b');
  });

  test('regra fora do dia ativo (0 s, não bloqueada) não esconde a que está valendo', () async {
    await expectWinner([_rule('a', remaining: 0), _rule('b', remaining: 900)], 'b');
  });

  test('bloqueada de outro site não interfere', () async {
    await expectWinner(
      [_rule('a'), _rule('b', remaining: 0, blocked: true, pattern: 'other.org')],
      'a',
    );
  });

  test('/blocked/state e a página /blocked usam a regra bloqueada', () async {
    for (final order in [
      [_rule('a'), _rule('b', remaining: 0, blocked: true)],
      [_rule('b', remaining: 0, blocked: true), _rule('a')],
    ]) {
      api.sites = order;
      expect(jsonDecode(await get('/blocked/state?url=$url')), {'blocked': true});
      final page = await get('/blocked?url=$url');
      expect(page, contains('Grupo-b'));
      expect(page, isNot(contains('Grupo-a')));
    }
  });

  group('regra parada hoje (0 s e não bloqueada) vale como sem regra', () {
    test('/api/check não casa nem pede respiro', () async {
      api.sites = [_rule('parada', remaining: 0, breath: 10)];
      final r = await check();
      expect(r['matched'], isFalse);
      expect(r['blocked'], isFalse);
      expect(r['requiresBreath'], isNot(isTrue));
    });

    test('/api/status não pede respiro, e a regra ativa continua pedindo', () async {
      api.sites = [
        _rule('parada', remaining: 0, breath: 10),
        _rule('ativa', breath: 10, pattern: 'other.org'),
        _rule('bloqueada', remaining: 0, blocked: true, breath: 10, pattern: 'third.org'),
      ];
      final body = jsonDecode(await get('/api/status')) as Map<String, dynamic>;
      final by = {for (final s in body['sites'] as List) s['entityId']: s};
      expect(by['parada']['requiresBreath'], isFalse);
      expect(by['parada']['isBlocked'], isFalse);
      expect(by['ativa']['requiresBreath'], isTrue);
      expect(by['bloqueada']['requiresBreath'], isFalse);
      expect(by['bloqueada']['isBlocked'], isTrue);
    });
  });

  group('relógio do sistema atrasado', () {
    final t0 = DateTime.utc(2026, 12, 24, 12);

    test('extensão sem contato não fica "conectada"', () {
      WebBlockServer.nowForTest = () => t0;
      WebBlockServer.recordExtensionContact(browser: 'edge');
      expect(WebBlockServer.isExtensionConnected, isTrue);
      expect(WebBlockServer.isBrowserExtensionConnected('edge'), isTrue);
      // Ajuste pequeno (NTP) não derruba.
      WebBlockServer.nowForTest = () => t0.subtract(const Duration(seconds: 3));
      expect(WebBlockServer.isBrowserExtensionConnected('edge'), isTrue);

      WebBlockServer.nowForTest = () => t0.subtract(const Duration(days: 1));
      expect(WebBlockServer.isExtensionConnected, isFalse);
      expect(WebBlockServer.isBrowserExtensionConnected('edge'), isFalse);
      expect(WebBlockServer.connectedBrowserTimestamps(), isEmpty);
      // O próximo contato volta a valer com a hora nova.
      WebBlockServer.recordExtensionContact(browser: 'edge');
      expect(WebBlockServer.isBrowserExtensionConnected('edge'), isTrue);
    });

    Future<void> breathe() async {
      final base = 'http://127.0.0.1:${WebBlockServer.port}';
      final req = await client.postUrl(Uri.parse('$base/api/breath/complete'));
      req.headers.contentType = ContentType.json;
      req.headers.set('Origin', base);
      req.write(jsonEncode({'entityId': 'r', 'entity': 'example.org'}));
      final res = await req.close();
      expect(jsonDecode(await utf8.decoder.bind(res).join())['success'], isTrue);
    }

    test('folga do respiro acaba quando a hora volta para antes dela', () async {
      var wall = t0;
      WebBlockServer.nowForTest = () => wall;
      WebBlockServer.uptimeForTest = () => Duration.zero;
      api.sites = [_rule('r', breath: 10)];
      expect((await check())['requiresBreath'], isTrue);
      await breathe();
      expect((await check())['requiresBreath'], isFalse);
      wall = t0.subtract(const Duration(days: 1));
      expect((await check())['requiresBreath'], isTrue);
    });

    test('folga do respiro dura no máximo 10 min reais, mesmo atrasando aos poucos', () async {
      var wall = t0;
      var up = const Duration(hours: 1);
      WebBlockServer.nowForTest = () => wall;
      WebBlockServer.uptimeForTest = () => up;
      api.sites = [_rule('r', breath: 10)];
      await breathe();
      wall = t0.add(const Duration(minutes: 9));
      up += const Duration(minutes: 9);
      expect((await check())['requiresBreath'], isFalse);
      wall = t0.add(const Duration(minutes: 1)); // atrasou 9 min
      up += const Duration(minutes: 1);
      expect((await check())['requiresBreath'], isTrue);
    });
  });

  test('/api/ping (vigia do Guard) não conta como contato da extensão; /api/status conta', () async {
    final t0 = DateTime.utc(2030);
    // Contato antigo, já vencido: só um contato novo volta a "conectada".
    WebBlockServer.nowForTest = () => t0;
    WebBlockServer.recordExtensionContact();
    WebBlockServer.nowForTest = () => t0.add(const Duration(minutes: 5));
    expect(WebBlockServer.isExtensionConnected, isFalse);

    expect(jsonDecode(await get('/api/ping'))['pong'], isTrue);
    expect(WebBlockServer.isExtensionConnected, isFalse);

    await get('/api/status');
    expect(WebBlockServer.isExtensionConnected, isTrue);
  });
}
