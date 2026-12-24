// Lista de casos projetada antes do código:
//
// 1. Duas ou mais regras no mesmo site (casos fixos em tabela):
//    - bloqueada x com tempo restante -> bloqueada vence
//    - bloqueada x com respiro -> bloqueada vence
//    - com respiro x menor tempo restante -> respiro vence
//    - duas com tempo restante (sem bloqueio/respiro) -> menor tempo vence
//    - duas bloqueadas -> menor tempo restante vence
//    - duas pedindo respiro -> menor tempo restante vence
//    - regra parada hoje (remaining <= 0, !isBlocked) x regra ativa -> ativa vence
//    - todas as regras do site paradas hoje -> matched: false, blocked: false, requiresBreath != true
//    - regra de outro site bloqueada -> não interfere no site consultado
//    - 3+ regras mistas (parada + tempo + respiro + bloqueada) -> bloqueada vence
//
// 2. Ordem da lista:
//    - permutação / ordem reversa não muda o vencedor quando rank ou remainingSeconds diferem
//    - empate exato de rank e remainingSeconds -> primeira da lista vence
//
// 3. Folga do respiro e relógio mexido:
//    - antes de completar respiro -> requiresBreath: true
//    - após /api/breath/complete -> requiresBreath: false, graceUntil == now + 600
//    - relógio adiantado dentro de 599 s (e uptime < 600 s) -> folga ainda vale
//    - relógio adiantado >= 600 s -> folga expira (requiresBreath: true)
//    - relógio atrasado dentro da tolerância NTP (<= 5 s) -> folga ainda vale
//    - relógio atrasado > 5 s (ex.: -6 s ou -1 dia) -> folga expira imediatamente
//    - relógio atrasado aos poucos mantendo wall < until, mas uptime >= 600 s -> folga expira
//    - respiro completado em uma regra não libera outra regra diferente no mesmo site
//
// 4. Formas de escrever o endereço:
//    - maiúsculas (HTTPS://EXAMPLE.ORG/Path) -> casa com example.org
//    - prefixo www. (https://www.example.org) -> casa com example.org
//    - porta explícita (https://example.org:8443/x) -> casa com example.org
//    - subdomínio (https://a.b.example.org/y) -> casa com example.org
//    - caminho, query e fragmento (https://example.org/p/q?a=1#h) -> casa com example.org
//    - ponto final (https://example.org./ e https://EXAMPLE.ORG.:443/x) -> deve casar e bloquear (BUG se falhar)
//    - domínio parecido sem ponto (https://notexample.org/) -> não casa
//    - domínio que imita:
//      * example.org.evil.com -> não casa
//      * evil.com/example.org -> não casa
//      * evil.com/?u=https://example.org/ -> não casa
//      * http://evil.com@example.org/ -> casa (host real é example.org)
//      * http://example.org@evil.com/ -> não casa (host real é evil.com)
//    - bloqueio que chega durante a folga (cota acaba dentro dos 10 min) -> bloqueia na hora em /api/check e /api/status
//    - pergunta repetida 5x seguidas em /api/check -> mesma resposta sem gastar a folga
//
// 5. Site protegido do próprio Chronos:
//    - http://127.0.0.1:<porta>/blocked -> blocked: false, matched: false (mesmo com regra)
//    - http://localhost:4545/api/status -> blocked: false, matched: false
//    - chrome-extension://abcdef/breath.html -> blocked: false, matched: false
//    - moz-extension://abcdef/popup.html -> blocked: false, matched: false
//
// 6. Valores extremos:
//    - remainingSeconds negativo (-100) sem bloqueio -> tratada como parada hoje
//    - remainingSeconds negativo (-1) com bloqueio -> bloqueada vence
//    - remainingSeconds muito grande (1 << 30) -> tratada como ativa normal
//    - pattern vazio -> usa entityId como alvo
//    - muitas regras (20 regras no mesmo site) -> escolhe corretamente em tempo hábil
//
// 7. Casos sorteados (Random(semente), >= 300 combinações, CHRONOS_SEMENTE para repetir):
//    - gera conjuntos aleatórios de 1..8 regras (mesmo site + outros sites, bloqueadas,
//      com respiro, com tempo, paradas, valores extremos), permuta a lista, escolhe
//      variações de URL/relógio/respiro e confere propriedades invariantes entre
//      /api/check e /api/status usando oráculo independente.
//
// 8. Prova de que o teste pega erro (>= 4 defeitos injetados no verificador):
//    - defeito 1: regra com tempo vencendo bloqueada
//    - defeito 2: regra com tempo vencendo respiro
//    - defeito 3: regra parada hoje sendo escolhida ou pedindo respiro
//    - defeito 4: divergência entre /api/check e /api/status
//    - defeito 5: site protegido do Chronos retornando blocked: true

import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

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
  int dailyQuota = 3600,
  int consumed = 60,
}) =>
    SiteStatusDto(
      entityId: id,
      displayName: 'Grupo-$id',
      targetType: 'SITE',
      pattern: pattern,
      dailyQuotaSeconds: dailyQuota,
      consumedSeconds: consumed,
      remainingSeconds: remaining,
      isBlocked: blocked,
      emergencyTokensRemaining: 3,
      isWeekend: false,
      breathSeconds: breath,
    );

class _FixedCase {
  final String name;
  final List<SiteStatusDto> rules;
  final String url;
  final String? expectedId;
  final bool expectedBlocked;
  final bool expectedMatched;
  final bool expectedRequiresBreath;
  final bool checkReverseOrder;

  const _FixedCase({
    required this.name,
    required this.rules,
    this.url = 'https://example.org/',
    required this.expectedId,
    this.expectedBlocked = false,
    this.expectedMatched = true,
    this.expectedRequiresBreath = false,
    this.checkReverseOrder = true,
  });
}

/// Oráculo independente de [WebBlockServer]: extrai o host da URL e decide
/// qual regra deve vencer e se ela pede respiro, sem chamar funções privadas do servidor.
String _oracleHost(String rawUrl) {
  final uri = Uri.tryParse(rawUrl.contains('://') ? rawUrl : 'https://$rawUrl');
  if (uri == null) return '';
  var h = uri.host.toLowerCase();
  if (h.startsWith('www.')) h = h.substring(4);
  return h;
}

bool _oracleMatches(SiteStatusDto rule, String rawUrl) {
  final host = _oracleHost(rawUrl);
  final pat = (rule.pattern.trim().isEmpty ? rule.entityId : rule.pattern).trim().toLowerCase();
  if (host.isEmpty || pat.isEmpty) return false;
  return host == pat || host.endsWith('.$pat');
}

bool _oracleIsIdle(SiteStatusDto s) => !s.isBlocked && s.remainingSeconds <= 0;

int _oracleRank(SiteStatusDto s, Set<String> gracedIds) {
  if (s.isBlocked) return 0;
  final hasGrace = gracedIds.contains(s.entityId.toLowerCase());
  if (s.breathSeconds > 0 && !hasGrace) return 1;
  return 2;
}

SiteStatusDto? _oraclePickWinner(
  List<SiteStatusDto> rules,
  String url,
  Set<String> gracedIds,
) {
  SiteStatusDto? best;
  for (final r in rules) {
    if (_oracleIsIdle(r) || !_oracleMatches(r, url)) continue;
    if (best == null) {
      best = r;
      continue;
    }
    final rRank = _oracleRank(r, gracedIds);
    final bRank = _oracleRank(best, gracedIds);
    if (rRank < bRank || (rRank == bRank && r.remainingSeconds < best.remainingSeconds)) {
      best = r;
    }
  }
  return best;
}

void _verifyProperties({
  required List<SiteStatusDto> rules,
  required String url,
  required Map<String, dynamic> checkBody,
  required Map<String, dynamic> statusBody,
  required Set<String> gracedIds,
  required bool isSelfProtected,
  String context = '',
}) {
  if (isSelfProtected) {
    expect(checkBody['blocked'], isFalse, reason: '$context: protegido não bloqueia');
    expect(checkBody['matched'], isFalse, reason: '$context: protegido não casa');
    return;
  }

  final winner = _oraclePickWinner(rules, url, gracedIds);
  final statusList = (statusBody['sites'] as List).cast<Map<String, dynamic>>();
  final statusById = {for (final s in statusList) s['entityId'] as String: s};

  // Propriedade 1: /api/status tem todas as regras e respeita _isIdleRule em requiresBreath.
  expect(statusList.length, rules.length, reason: '$context: tamanho de /api/status');
  for (final r in rules) {
    final st = statusById[r.entityId];
    expect(st, isNotNull, reason: '$context: regra ${r.entityId} ausente em /api/status');
    final idle = _oracleIsIdle(r);
    final hasGrace = gracedIds.contains(r.entityId.toLowerCase());
    final expStatusBreath = !r.isBlocked && !idle && r.breathSeconds > 0 && !hasGrace;
    expect(st!['isBlocked'], r.isBlocked, reason: '$context: isBlocked em /api/status (${r.entityId})');
    expect(
      st['requiresBreath'],
      expStatusBreath,
      reason: '$context: requiresBreath em /api/status (${r.entityId})',
    );
  }

  if (winner == null) {
    expect(checkBody['blocked'], isFalse, reason: '$context: sem vencedora não bloqueia');
    expect(checkBody['matched'], isFalse, reason: '$context: sem vencedora matched=false');
    expect(checkBody['requiresBreath'], isNot(isTrue), reason: '$context: sem vencedora não pede respiro');
    return;
  }

  // Propriedade 2: vencedora nunca é parada hoje.
  expect(_oracleIsIdle(winner), isFalse, reason: '$context: vencedora não pode ser parada');

  // Propriedade 3: /api/check bate com o oráculo.
  final expBreath = !winner.isBlocked &&
      winner.breathSeconds > 0 &&
      !gracedIds.contains(winner.entityId.toLowerCase());
  expect(checkBody['entityId'], winner.entityId, reason: '$context: entityId vencedor');
  expect(checkBody['blocked'], winner.isBlocked, reason: '$context: blocked');
  expect(checkBody['requiresBreath'], expBreath, reason: '$context: requiresBreath');

  // Propriedade 4: /api/check e /api/status concordam na regra vencedora.
  final stWinner = statusById[winner.entityId]!;
  expect(
    checkBody['blocked'],
    stWinner['isBlocked'],
    reason: '$context: /api/check e /api/status divergem em blocked',
  );
  expect(
    checkBody['requiresBreath'],
    stWinner['requiresBreath'],
    reason: '$context: /api/check e /api/status divergem em requiresBreath',
  );
  expect(
    checkBody['breathGraceUntil'],
    stWinner['breathGraceUntil'],
    reason: '$context: /api/check e /api/status divergem em breathGraceUntil',
  );
}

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

  Future<Map<String, dynamic>> getJson(String path) async {
    final req = await client.getUrl(Uri.parse('http://127.0.0.1:${WebBlockServer.port}$path'));
    final res = await req.close();
    expect(res.statusCode, HttpStatus.ok);
    return jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
  }

  Future<Map<String, dynamic>> checkUrl(String url) =>
      getJson('/api/check?url=${Uri.encodeQueryComponent(url)}');

  Future<Map<String, dynamic>> statusAll() => getJson('/api/status');

  Future<Map<String, dynamic>> completeBreath(String entityId, String entity) async {
    final base = 'http://127.0.0.1:${WebBlockServer.port}';
    final req = await client.postUrl(Uri.parse('$base/api/breath/complete'));
    req.headers.contentType = ContentType.json;
    req.headers.set('Origin', base);
    req.write(jsonEncode({'entityId': entityId, 'entity': entity}));
    final res = await req.close();
    expect(res.statusCode, HttpStatus.ok);
    return jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
  }

  group('casos fixos em tabela', () {
    final cases = <_FixedCase>[
      _FixedCase(
        name: 'bloqueada vence regra com tempo restante',
        rules: [_rule('a', remaining: 1200), _rule('b', remaining: 0, blocked: true)],
        expectedId: 'b',
        expectedBlocked: true,
      ),
      _FixedCase(
        name: 'bloqueada vence regra que pede respiro',
        rules: [_rule('a', remaining: 1200, breath: 15), _rule('b', remaining: 0, blocked: true, breath: 15)],
        expectedId: 'b',
        expectedBlocked: true,
      ),
      _FixedCase(
        name: 'respiro vence regra de menor tempo restante',
        rules: [_rule('a', remaining: 10), _rule('b', remaining: 3000, breath: 5)],
        expectedId: 'b',
        expectedRequiresBreath: true,
      ),
      _FixedCase(
        name: 'sem bloqueio nem respiro, menor tempo restante vence',
        rules: [_rule('a', remaining: 900), _rule('b', remaining: 45), _rule('c', remaining: 300)],
        expectedId: 'b',
      ),
      _FixedCase(
        name: 'duas bloqueadas: menor tempo restante vence',
        rules: [_rule('a', remaining: 10, blocked: true), _rule('b', remaining: 0, blocked: true)],
        expectedId: 'b',
        expectedBlocked: true,
      ),
      _FixedCase(
        name: 'duas com respiro: menor tempo restante vence',
        rules: [_rule('a', remaining: 500, breath: 10), _rule('b', remaining: 120, breath: 20)],
        expectedId: 'b',
        expectedRequiresBreath: true,
      ),
      _FixedCase(
        name: 'regra parada hoje (0s, !blocked) ignorada em favor da ativa',
        rules: [_rule('parada', remaining: 0, breath: 10), _rule('ativa', remaining: 1800)],
        expectedId: 'ativa',
      ),
      _FixedCase(
        name: 'todas paradas hoje -> sem match',
        rules: [_rule('p1', remaining: 0, breath: 10), _rule('p2', remaining: -5, breath: 5)],
        expectedId: null,
        expectedMatched: false,
      ),
      _FixedCase(
        name: 'regra bloqueada de outro site não interfere',
        rules: [_rule('a', remaining: 600), _rule('b', remaining: 0, blocked: true, pattern: 'other.org')],
        expectedId: 'a',
      ),
      _FixedCase(
        name: 'múltiplas regras mistas: bloqueada vence todas',
        rules: [
          _rule('parada', remaining: 0, breath: 10),
          _rule('tempo', remaining: 30),
          _rule('respiro', remaining: 600, breath: 10),
          _rule('bloq', remaining: 0, blocked: true),
        ],
        expectedId: 'bloq',
        expectedBlocked: true,
      ),
      _FixedCase(
        name: 'empate exato de rank e tempo: primeira da lista vence',
        rules: [_rule('primeira', remaining: 500), _rule('segunda', remaining: 500)],
        expectedId: 'primeira',
        checkReverseOrder: false,
      ),
      _FixedCase(
        name: 'endereço em maiúsculas casa',
        rules: [_rule('a', remaining: 400)],
        url: 'HTTPS://EXAMPLE.ORG/Login',
        expectedId: 'a',
      ),
      _FixedCase(
        name: 'endereço com www. casa',
        rules: [_rule('a', remaining: 400)],
        url: 'https://www.example.org/home',
        expectedId: 'a',
      ),
      _FixedCase(
        name: 'endereço com porta explícita casa',
        rules: [_rule('a', remaining: 400)],
        url: 'https://example.org:8443/app',
        expectedId: 'a',
      ),
      _FixedCase(
        name: 'subdomínio casa com regra do domínio raiz',
        rules: [_rule('a', remaining: 400)],
        url: 'https://sub.deep.example.org/x?k=1#top',
        expectedId: 'a',
      ),
      _FixedCase(
        name: 'domínio parecido sem separador de ponto não casa',
        rules: [_rule('a', remaining: 400, blocked: true)],
        url: 'https://notexample.org/',
        expectedId: null,
        expectedMatched: false,
      ),
      _FixedCase(
        name: 'domínio que imita: sufixo extra (example.org.evil.com) não casa',
        rules: [_rule('a', remaining: 400, blocked: true)],
        url: 'https://example.org.evil.com/',
        expectedId: null,
        expectedMatched: false,
      ),
      _FixedCase(
        name: 'domínio que imita: no caminho (evil.com/example.org) não casa',
        rules: [_rule('a', remaining: 400, blocked: true)],
        url: 'https://evil.com/example.org',
        expectedId: null,
        expectedMatched: false,
      ),
      _FixedCase(
        name: 'domínio que imita: na query (evil.com/?u=https://example.org/) não casa',
        rules: [_rule('a', remaining: 400, blocked: true)],
        url: 'https://evil.com/?u=https://example.org/',
        expectedId: null,
        expectedMatched: false,
      ),
      _FixedCase(
        name: 'domínio que imita: userinfo antes do host real (http://evil.com@example.org/) casa',
        rules: [_rule('a', remaining: 400, blocked: true)],
        url: 'http://evil.com@example.org/',
        expectedId: 'a',
        expectedBlocked: true,
      ),
      _FixedCase(
        name: 'domínio que imita: userinfo com alvo antes de host falso (http://example.org@evil.com/) não casa',
        rules: [_rule('a', remaining: 400, blocked: true)],
        url: 'http://example.org@evil.com/',
        expectedId: null,
        expectedMatched: false,
      ),
      _FixedCase(
        name: 'valor extremo: remaining negativo sem bloqueio é parada',
        rules: [_rule('neg', remaining: -999, breath: 15), _rule('ok', remaining: 10)],
        expectedId: 'ok',
      ),
      _FixedCase(
        name: 'valor extremo: remaining negativo com bloqueio vence',
        rules: [_rule('ok', remaining: 10), _rule('negb', remaining: -1, blocked: true)],
        expectedId: 'negb',
        expectedBlocked: true,
      ),
      _FixedCase(
        name: 'valor extremo: remaining muito grande (1 << 30)',
        rules: [_rule('big', remaining: 1 << 30)],
        expectedId: 'big',
      ),
      _FixedCase(
        name: 'pattern vazio usa entityId como alvo',
        rules: [_rule('example.org', remaining: 250, pattern: '')],
        expectedId: 'example.org',
      ),
    ];

    for (final c in cases) {
      test(c.name, () async {
        final orders = c.checkReverseOrder ? [c.rules, c.rules.reversed.toList()] : [c.rules];
        for (final order in orders) {
          api.sites = order;
          final chk = await checkUrl(c.url);
          final st = await statusAll();
          if (c.expectedId == null) {
            expect(chk['matched'], c.expectedMatched);
            expect(chk['blocked'], isFalse);
            expect(chk['requiresBreath'], isNot(isTrue));
          } else {
            expect(chk['matched'], isNot(isFalse));
            expect(chk['entityId'], c.expectedId);
            expect(chk['blocked'], c.expectedBlocked);
            expect(chk['requiresBreath'], c.expectedRequiresBreath);
          }
          _verifyProperties(
            rules: order,
            url: c.url,
            checkBody: chk,
            statusBody: st,
            gracedIds: const {},
            isSelfProtected: false,
            context: c.name,
          );
        }
      });
    }

    test(
      'endereço com ponto final (example.org. e EXAMPLE.ORG.:443/x) casa e bloqueia',
      () async {
        api.sites = [_rule('a', remaining: 400, blocked: true)];
        for (final u in ['https://example.org./', 'https://EXAMPLE.ORG.:443/x']) {
          final chk = await checkUrl(u);
          expect(chk['matched'], isNot(isFalse), reason: u);
          expect(chk['entityId'], 'a', reason: u);
          expect(chk['blocked'], isTrue, reason: u);
        }
      },
    );

    test('muitas regras (20) no mesmo site escolhe corretamente', () async {
      final rules = List.generate(
        20,
        (i) => _rule('r$i', remaining: 2000 - i * 50, breath: i == 17 ? 10 : 0),
      );
      api.sites = rules;
      final chk = await checkUrl('https://example.org/');
      expect(chk['entityId'], 'r17');
      expect(chk['requiresBreath'], isTrue);
    });
  });

  group('sites protegidos do próprio Chronos', () {
    test('loopback na porta do servidor, localhost:4545 e páginas de extensão nunca bloqueiam', () async {
      api.sites = [
        _rule('local', remaining: 0, blocked: true, pattern: '127.0.0.1'),
        _rule('lh', remaining: 0, blocked: true, pattern: 'localhost'),
      ];
      final protectedUrls = [
        'http://127.0.0.1:${WebBlockServer.port}/blocked?url=https://example.org',
        'http://localhost:4545/api/status',
        'chrome-extension://abcdefghijklmnop/breath.html',
        'moz-extension://12345678-1234-1234-1234-123456789012/popup.html',
      ];
      for (final u in protectedUrls) {
        final chk = await checkUrl(u);
        final st = await statusAll();
        _verifyProperties(
          rules: api.sites,
          url: u,
          checkBody: chk,
          statusBody: st,
          gracedIds: const {},
          isSelfProtected: true,
          context: u,
        );
      }
    });
  });

  group('folga do respiro e relógio mexido', () {
    final t0 = DateTime.utc(2026, 12, 24, 15, 0, 0);

    test('folga dura 599s e expira aos 600s no relógio normal', () async {
      var wall = t0;
      var up = Duration.zero;
      WebBlockServer.nowForTest = () => wall;
      WebBlockServer.uptimeForTest = () => up;
      api.sites = [_rule('r1', remaining: 1000, breath: 10)];

      expect((await checkUrl('https://example.org/'))['requiresBreath'], isTrue);
      final br = await completeBreath('r1', 'example.org');
      expect(br['success'], isTrue);
      expect(br['graceUntil'], (t0.millisecondsSinceEpoch ~/ 1000) + 600);

      wall = t0.add(const Duration(seconds: 599));
      up = const Duration(seconds: 599);
      expect((await checkUrl('https://example.org/'))['requiresBreath'], isFalse);

      wall = t0.add(const Duration(seconds: 600));
      up = const Duration(seconds: 600);
      expect((await checkUrl('https://example.org/'))['requiresBreath'], isTrue);
    });

    test('atraso pequeno de NTP (<= 5s) mantém folga; > 5s expira imediatamente', () async {
      var wall = t0;
      WebBlockServer.nowForTest = () => wall;
      WebBlockServer.uptimeForTest = () => Duration.zero;
      api.sites = [_rule('r2', remaining: 1000, breath: 10)];

      await completeBreath('r2', 'example.org');
      wall = t0.subtract(const Duration(seconds: 5));
      expect((await checkUrl('https://example.org/'))['requiresBreath'], isFalse);

      wall = t0.subtract(const Duration(seconds: 6));
      expect((await checkUrl('https://example.org/'))['requiresBreath'], isTrue);
    });

    test('respiro em uma regra não libera outra regra no mesmo site', () async {
      WebBlockServer.nowForTest = () => t0;
      WebBlockServer.uptimeForTest = () => Duration.zero;
      api.sites = [
        _rule('rA', remaining: 1000, breath: 10),
        _rule('rB', remaining: 500, breath: 15),
      ];
      await completeBreath('rB', 'example.org');
      final chk = await checkUrl('https://example.org/');
      expect(chk['entityId'], 'rA');
      expect(chk['requiresBreath'], isTrue);
    });

    test('bloqueio que chega durante a folga bloqueia na hora em /api/check e /api/status', () async {
      var wall = t0;
      var up = Duration.zero;
      WebBlockServer.nowForTest = () => wall;
      WebBlockServer.uptimeForTest = () => up;
      api.sites = [_rule('r3', remaining: 1000, breath: 10)];

      expect((await checkUrl('https://example.org/'))['requiresBreath'], isTrue);
      final br = await completeBreath('r3', 'example.org');
      expect(br['success'], isTrue);

      // Dentro dos 10 min ainda está na folga.
      wall = t0.add(const Duration(seconds: 120));
      up = const Duration(seconds: 120);
      final mid = await checkUrl('https://example.org/');
      expect(mid['blocked'], isFalse);
      expect(mid['requiresBreath'], isFalse);

      // Cota acaba dentro da folga: regra vira bloqueada.
      wall = t0.add(const Duration(seconds: 180));
      up = const Duration(seconds: 180);
      api.sites = [_rule('r3', remaining: 0, blocked: true, breath: 10)];
      final chk = await checkUrl('https://example.org/');
      final st = await statusAll();
      expect(chk['matched'], isNot(isFalse));
      expect(chk['entityId'], 'r3');
      expect(chk['blocked'], isTrue);
      expect(chk['requiresBreath'], isNot(isTrue));
      final stList = (st['sites'] as List).cast<Map<String, dynamic>>();
      final stR3 = stList.firstWhere((s) => s['entityId'] == 'r3');
      expect(stR3['isBlocked'], isTrue);
      expect(stR3['requiresBreath'], isFalse);
    });

    test('pergunta repetida 5 vezes seguidas retorna a mesma resposta sem gastar a folga', () async {
      var wall = t0;
      var up = Duration.zero;
      WebBlockServer.nowForTest = () => wall;
      WebBlockServer.uptimeForTest = () => up;
      api.sites = [_rule('r4', remaining: 1000, breath: 10)];

      // 5x antes do respiro: todas idênticas pedindo respiro.
      final firstBefore = await checkUrl('https://example.org/');
      for (var i = 0; i < 4; i++) {
        final rep = await checkUrl('https://example.org/');
        expect(rep, equals(firstBefore), reason: 'antes do respiro rep=$i');
      }
      expect(firstBefore['requiresBreath'], isTrue);

      // Completa o respiro e pergunta 5x seguidas dentro da folga.
      await completeBreath('r4', 'example.org');
      wall = t0.add(const Duration(seconds: 60));
      up = const Duration(seconds: 60);
      final firstDuring = await checkUrl('https://example.org/');
      expect(firstDuring['requiresBreath'], isFalse);
      expect(firstDuring['breathGraceUntil'], (t0.millisecondsSinceEpoch ~/ 1000) + 600);
      for (var i = 0; i < 4; i++) {
        final rep = await checkUrl('https://example.org/');
        expect(rep, equals(firstDuring), reason: 'durante a folga rep=$i');
      }
    });
  });

  group('casos sorteados (propriedades)', () {
    test('350 combinações aleatórias preservam todas as propriedades', () async {
      final sw = Stopwatch()..start();
      final envSeed = int.tryParse(Platform.environment['CHRONOS_SEMENTE'] ?? '');
      final seed = envSeed ?? 20261223;
      final rng = Random(seed);

      const patterns = ['example.org', 'video.net', 'social.app', 'news.com'];
      const urlVariants = [
        'https://example.org/',
        'HTTPS://WWW.EXAMPLE.ORG/watch?v=1',
        'https://sub.example.org:8443/feed#top',
        'http://127.0.0.1:4545/api/status',
        'https://unmatched.test/',
        'https://example.org.evil.com/',
        'https://evil.com/example.org',
        'https://evil.com/?u=https://example.org/',
        'http://evil.com@example.org/',
        'http://example.org@evil.com/',
      ];

      for (var iter = 0; iter < 350; iter++) {
        final tBase = DateTime.utc(2026, 12, 24, 12, 0, 0);
        var wall = tBase;
        var up = Duration.zero;
        WebBlockServer.nowForTest = () => wall;
        WebBlockServer.uptimeForTest = () => up;

        final count = 1 + rng.nextInt(8);
        final rules = <SiteStatusDto>[];
        // Garante tempos distintos ou controlados para evitar ambiguidade de empate em permutações,
        // mas ainda testa empates ocasionais em 10% das iterações.
        final allowTie = rng.nextInt(10) == 0;
        for (var i = 0; i < count; i++) {
          final pat = i == 0 ? 'example.org' : patterns[rng.nextInt(patterns.length)];
          final kind = rng.nextInt(5);
          final blocked = kind == 0;
          final idle = kind == 1;
          final breath = (kind == 2 || (blocked && rng.nextBool())) ? (5 + rng.nextInt(25)) : 0;
          final remaining = idle
              ? (rng.nextBool() ? 0 : -rng.nextInt(500))
              : (blocked
                  ? (rng.nextBool() ? 0 : -1)
                  : (allowTie ? 300 : (10 + i * 100 + rng.nextInt(50))));
          rules.add(
            _rule(
              's_${iter}_$i',
              pattern: pat,
              blocked: blocked,
              breath: breath,
              remaining: remaining,
              consumed: rng.nextBool() ? 0 : 120,
            ),
          );
        }

        // Embaralha a ordem da lista.
        rules.shuffle(rng);
        api.sites = rules;

        // Opcionalmente completa o respiro de uma regra sorteada e mexe no relógio.
        final gracedIds = <String>{};
        if (rng.nextBool()) {
          final target = rules[rng.nextInt(rules.length)];
          final br = await completeBreath(target.entityId, target.pattern);
          if (br['success'] == true) {
            final clockAction = rng.nextInt(4);
            if (clockAction == 0) {
              // Ainda dentro da folga.
              wall = tBase.add(Duration(seconds: rng.nextInt(590)));
              up = wall.difference(tBase);
              gracedIds.add(target.entityId.toLowerCase());
            } else if (clockAction == 1) {
              // Expirado por tempo real.
              wall = tBase.add(Duration(seconds: 600 + rng.nextInt(300)));
              up = wall.difference(tBase);
            } else if (clockAction == 2) {
              // Relógio atrasado além da tolerância NTP (> 5s).
              wall = tBase.subtract(Duration(seconds: 6 + rng.nextInt(120)));
            } else {
              // Relógio atrasado dentro da tolerância NTP (<= 5s).
              wall = tBase.subtract(Duration(seconds: rng.nextInt(6)));
              gracedIds.add(target.entityId.toLowerCase());
            }
          }
        }

        final url = urlVariants[rng.nextInt(urlVariants.length)];
        final isSelf = url.contains('127.0.0.1:4545');
        final chk = await checkUrl(url);
        final st = await statusAll();

        final desc = 'seed=$seed iter=$iter url=$url rules=${rules.map((r) => "${r.entityId}(${r.pattern},b=${r.isBlocked},br=${r.breathSeconds},rem=${r.remainingSeconds})").join(";")}';
        try {
          _verifyProperties(
            rules: rules,
            url: url,
            checkBody: chk,
            statusBody: st,
            gracedIds: gracedIds,
            isSelfProtected: isSelf,
            context: desc,
          );

          // Virada de regra para bloqueada no meio da sequência (inclusive se estiver em folga).
          if (rng.nextBool()) {
            final idx = rng.nextInt(rules.length);
            final old = rules[idx];
            rules[idx] = _rule(
              old.entityId,
              pattern: old.pattern,
              remaining: 0,
              blocked: true,
              breath: old.breathSeconds,
              dailyQuota: old.dailyQuotaSeconds,
              consumed: old.dailyQuotaSeconds,
            );
            api.sites = rules;
            final chkAfter = await checkUrl(url);
            final stAfter = await statusAll();
            _verifyProperties(
              rules: rules,
              url: url,
              checkBody: chkAfter,
              statusBody: stAfter,
              gracedIds: gracedIds,
              isSelfProtected: isSelf,
              context: '$desc [virada-bloqueada:${old.entityId}]',
            );
          }
        } catch (e) {
          // Imprime semente e combinação exatamente como pedido na spec.
          // ignore: avoid_print
          print('FALHA SORTEADA: $desc');
          rethrow;
        }
      }

      sw.stop();
      expect(sw.elapsedMilliseconds, lessThan(60000), reason: 'deve rodar em < 60 s');
    });

    test(
      '50 combinações sorteadas com ponto final preservam propriedades',
      () async {
        final envSeed = int.tryParse(Platform.environment['CHRONOS_SEMENTE'] ?? '');
        final seed = (envSeed ?? 20261223) + 1;
        final rng = Random(seed);
        const trailingUrls = [
          'https://example.org./',
          'https://EXAMPLE.ORG.:443/x',
        ];
        for (var iter = 0; iter < 50; iter++) {
          final rules = [_rule('s_$iter', blocked: true, remaining: 0)];
          api.sites = rules;
          final url = trailingUrls[rng.nextInt(trailingUrls.length)];
          final chk = await checkUrl(url);
          expect(chk['matched'], isNot(isFalse), reason: 'seed=$seed iter=$iter url=$url');
          expect(chk['blocked'], isTrue, reason: 'seed=$seed iter=$iter url=$url');
        }
      },
    );
  });

  group('prova de que o teste pega erro (defeitos injetados)', () {
    test('5 defeitos injetados falham na verificação de propriedades', () {
      final rules = [
        _rule('parada', remaining: 0, breath: 10),
        _rule('tempo', remaining: 50),
        _rule('respiro', remaining: 600, breath: 10),
        _rule('bloq', remaining: 0, blocked: true),
      ];
      final statusOk = {
        'sites': [
          {'entityId': 'parada', 'isBlocked': false, 'requiresBreath': false, 'breathGraceUntil': null},
          {'entityId': 'tempo', 'isBlocked': false, 'requiresBreath': false, 'breathGraceUntil': null},
          {'entityId': 'respiro', 'isBlocked': false, 'requiresBreath': true, 'breathGraceUntil': null},
          {'entityId': 'bloq', 'isBlocked': true, 'requiresBreath': false, 'breathGraceUntil': null},
        ],
      };

      // Defeito 1: regra com tempo vencendo a bloqueada.
      expect(
        () => _verifyProperties(
          rules: rules,
          url: 'https://example.org/',
          checkBody: {'entityId': 'tempo', 'blocked': false, 'requiresBreath': false, 'breathGraceUntil': null},
          statusBody: statusOk,
          gracedIds: const {},
          isSelfProtected: false,
          context: 'defeito-1',
        ),
        throwsA(isA<TestFailure>()),
      );

      // Defeito 2: regra com tempo vencendo a que pede respiro (sem bloqueada).
      final noBlockRules = rules.where((r) => !r.isBlocked).toList();
      final statusNoBlock = {
        'sites': (statusOk['sites'] as List).where((s) => s['entityId'] != 'bloq').toList(),
      };
      expect(
        () => _verifyProperties(
          rules: noBlockRules,
          url: 'https://example.org/',
          checkBody: {'entityId': 'tempo', 'blocked': false, 'requiresBreath': false, 'breathGraceUntil': null},
          statusBody: statusNoBlock,
          gracedIds: const {},
          isSelfProtected: false,
          context: 'defeito-2',
        ),
        throwsA(isA<TestFailure>()),
      );

      // Defeito 3: regra parada hoje pedindo respiro em /api/status.
      final statusBugParada = {
        'sites': [
          {'entityId': 'parada', 'isBlocked': false, 'requiresBreath': true, 'breathGraceUntil': null},
          {'entityId': 'tempo', 'isBlocked': false, 'requiresBreath': false, 'breathGraceUntil': null},
          {'entityId': 'respiro', 'isBlocked': false, 'requiresBreath': true, 'breathGraceUntil': null},
          {'entityId': 'bloq', 'isBlocked': true, 'requiresBreath': false, 'breathGraceUntil': null},
        ],
      };
      expect(
        () => _verifyProperties(
          rules: rules,
          url: 'https://example.org/',
          checkBody: {'entityId': 'bloq', 'blocked': true, 'requiresBreath': false, 'breathGraceUntil': null},
          statusBody: statusBugParada,
          gracedIds: const {},
          isSelfProtected: false,
          context: 'defeito-3',
        ),
        throwsA(isA<TestFailure>()),
      );

      // Defeito 4: divergência entre /api/check e /api/status.
      expect(
        () => _verifyProperties(
          rules: noBlockRules,
          url: 'https://example.org/',
          checkBody: {'entityId': 'respiro', 'blocked': false, 'requiresBreath': false, 'breathGraceUntil': null},
          statusBody: statusNoBlock,
          gracedIds: const {},
          isSelfProtected: false,
          context: 'defeito-4',
        ),
        throwsA(isA<TestFailure>()),
      );

      // Defeito 5: site protegido do próprio Chronos retornando blocked: true.
      expect(
        () => _verifyProperties(
          rules: rules,
          url: 'http://127.0.0.1:4545/blocked',
          checkBody: {'blocked': true, 'matched': true},
          statusBody: statusOk,
          gracedIds: const {},
          isSelfProtected: true,
          context: 'defeito-5',
        ),
        throwsA(isA<TestFailure>()),
      );
    });
  });
}
