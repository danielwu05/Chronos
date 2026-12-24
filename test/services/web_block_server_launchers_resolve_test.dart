import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

/// J-09: `/api/launchers/resolve` do servidor Dart (Windows/Android) tem de decidir igual ao
/// `decide_app_block` do Rust (Linux).
class _FakeApi extends FakeRustLibApi {
  bool filterEnabled = true;
  List<String> tags = [];
  List<String> names = [];
  Future<LauncherGameDto?> Function(String query, int? appId) lookup = (_, _) async => null;
  Map<String, String> canonical = {};
  int lookups = 0;

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async {
    final base = await super.crateApiSimpleGetFocusFilters();
    return FocusFiltersDto(
      blockShorts: base.blockShorts,
      grayscaleMode: base.grayscaleMode,
      educationalOnly: base.educationalOnly,
      blockFeed: base.blockFeed,
      blockComments: base.blockComments,
      blockNotifications: base.blockNotifications,
      ytBlockShorts: base.ytBlockShorts,
      ytBlockPlayables: base.ytBlockPlayables,
      ytEducationalMode: base.ytEducationalMode,
      ytBlockSidebar: base.ytBlockSidebar,
      ytBlockComments: base.ytBlockComments,
      ytShowOnlyEnabled: base.ytShowOnlyEnabled,
      ytShowOnlyTypes: base.ytShowOnlyTypes,
      igBlockReels: base.igBlockReels,
      igBlockFeed: base.igBlockFeed,
      igBlockComments: base.igBlockComments,
      ttBlockFeed: base.ttBlockFeed,
      rdBlockFeed: base.rdBlockFeed,
      rdBlockComments: base.rdBlockComments,
      twBlockFeed: base.twBlockFeed,
      twBlockTrends: base.twBlockTrends,
      twBlockSensitive: base.twBlockSensitive,
      rdBlockNsfw: base.rdBlockNsfw,
      liBlockFeed: base.liBlockFeed,
      globalGrayscale: base.globalGrayscale,
      globalBlockNotifications: base.globalBlockNotifications,
      hudAlpha: base.hudAlpha,
      hudHideToEye: base.hudHideToEye,
      hudScale: base.hudScale,
      launcherFilterEnabled: filterEnabled,
      launcherBlockedTags: tags,
      launcherBlockedNames: names,
    );
  }

  @override
  Future<LauncherGameDto?> crateApiSimpleLookupSteamGameMetadata({
    required String query,
    int? appId,
  }) {
    lookups++;
    return lookup(query, appId);
  }

  @override
  Future<List<TagDisplayEntryDto>> crateApiSimpleGetTagDisplayMap({
    required List<String> tags,
    String? lang,
  }) async =>
      [
        for (final t in tags)
          TagDisplayEntryDto(canonicalEn: canonical[t] ?? t, displayName: t),
      ];
}

LauncherGameDto _game(
  String title, {
  int? appId,
  List<String> tags = const [],
  List<String> genres = const [],
  String launcher = 'Steam API',
}) =>
    LauncherGameDto(
      id: 'x',
      launcher: launcher,
      appId: appId,
      title: title,
      tags: tags,
      genres: genres,
      categories: const [],
    );

/// O que o Rust devolve por `lookup_steam_game_metadata` quando o provedor falhou e não há tags.
LauncherGameDto _failed({String title = '', List<String> genres = const []}) =>
    _game(title, genres: genres, launcher: 'lookup_failed');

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
    api
      ..filterEnabled = true
      ..tags = ['Hentai']
      ..names = []
      ..canonical = {}
      ..lookups = 0
      ..lookup = (_, _) async => _failed();
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
  });

  tearDown(() async {
    client.close(force: true);
    HttpOverrides.global = prev;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(clearToken: true, requireAuth: Platform.isAndroid);
  });

  Future<List<Map<String, dynamic>>> resolve(List<Map<String, dynamic>> items) async {
    final base = 'http://127.0.0.1:${WebBlockServer.port}';
    final req = await client.postUrl(Uri.parse('$base/api/launchers/resolve'));
    req.headers.contentType = ContentType.json;
    req.headers.set('Origin', base);
    req.write(jsonEncode({'items': items}));
    final res = await req.close();
    final body = await utf8.decoder.bind(res).join();
    expect(res.statusCode, HttpStatus.ok, reason: body);
    return ((jsonDecode(body) as Map)['results'] as List).cast<Map<String, dynamic>>();
  }

  const steamItem = {
    'id': 'nav',
    'appId': 777001,
    'url': 'https://store.steampowered.com/app/777001/',
    'title': 'Portal 2',
  };

  void expectFailClosed(Map<String, dynamic> r) {
    expect(r['blocked'], isTrue);
    expect(r['matchType'], 'FAIL_CLOSED');
    expect(r['matchedTerm'], isNull);
    expect(r['transientError'], isTrue);
    expect(r['reason'], contains('bloqueado por segurança'));
  }

  group('J-09 falha ao buscar tags', () {
    test('provedor fora do ar + tag ativa → bloqueia', () async {
      final r = (await resolve([steamItem])).single;
      expectFailClosed(r);
      expect(r['title'], 'Portal 2');
      expect(r['appId'], 777001);
    });

    test('exceção da ponte também conta como falha', () async {
      api.lookup = (_, _) async => throw StateError('ponte caiu');
      expectFailClosed((await resolve([steamItem])).single);
    });

    test('falha com só gêneros conhecidos (appdetails parcial) → bloqueia', () async {
      api.lookup = (_, _) async => _failed(title: 'Portal 2', genres: ['Action']);
      expectFailClosed((await resolve([steamItem])).single);
    });

    test('gênero parcial que casa com a tag proibida → motivo é a TAG', () async {
      api.tags = ['Action'];
      api.lookup = (_, _) async => _failed(title: 'Portal 2', genres: ['Action']);
      final r = (await resolve([steamItem])).single;
      expect(r['blocked'], isTrue);
      expect(r['matchType'], 'TAG');
      expect(r['reason'], isNot(contains('lookup_failed')));
    });

    test('sem tag ativa (só nome) → libera', () async {
      api
        ..tags = []
        ..names = ['Hades'];
      final r = (await resolve([steamItem])).single;
      expect(r['blocked'], isFalse);
      expect(r['transientError'], isTrue);
    });

    test('filtro desligado → libera e nem consulta', () async {
      api.filterEnabled = false;
      final r = (await resolve([steamItem])).single;
      expect(r['blocked'], isFalse);
      expect(r['transientError'], isFalse);
      expect(api.lookups, 0);
    });

    test('tags lidas na página → libera (tag conhecida e limpa)', () async {
      final r = (await resolve([
        {...steamItem, 'siteTags': ['Puzzle']},
      ])).single;
      expect(r['blocked'], isFalse);
    });

    test('página genérica da loja, sem jogo → libera e nem consulta', () async {
      final rs = await resolve([
        {'id': 'a', 'url': 'https://store.steampowered.com/', 'title': 'Welcome to Steam'},
        {'id': 'b', 'url': 'https://store.steampowered.com/', 'title': ''},
        {'id': 'c', 'url': 'https://www.gog.com/', 'title': 'GOG.com'},
      ]);
      expect(rs.map((r) => r['blocked']), everyElement(isFalse));
      expect(api.lookups, 0);
    });

    test('página que não é de loja → libera', () async {
      final r = (await resolve([
        {'id': 'x', 'url': 'https://pt.wikipedia.org/wiki/Portal_2', 'title': 'Portal 2'},
      ])).single;
      expect(r['blocked'], isFalse);
    });

    test('busca na loja não é jogo: usa o termo como tag, sem consulta', () async {
      final rs = await resolve([
        {'id': 'a', 'url': 'https://store.steampowered.com/search?term=zelda', 'title': 'zelda', 'isSearchQuery': true},
        {'id': 'b', 'url': 'https://store.steampowered.com/search?term=hentai', 'title': 'hentai', 'isSearchQuery': true},
      ]);
      expect(rs[0]['blocked'], isFalse);
      expect(rs[1]['blocked'], isTrue);
      expect(api.lookups, 0);
    });

    test('provedor volta: a consulta seguinte libera o jogo limpo e bloqueia o proibido', () async {
      expectFailClosed((await resolve([steamItem])).single);
      api.lookup = (_, _) async => _game('Portal 2', appId: 777001, tags: ['Puzzle']);
      final ok = (await resolve([steamItem])).single;
      expect(ok['blocked'], isFalse);
      expect(ok['transientError'], isFalse);
      api.lookup = (_, _) async => _game('Portal 2', appId: 777001, tags: ['Hentai']);
      expect((await resolve([steamItem])).single['matchType'], 'TAG');
    });

    test('não encontrado sem erro → libera (como no Rust)', () async {
      api.lookup = (_, _) async => null;
      final r = (await resolve([steamItem])).single;
      expect(r['blocked'], isFalse);
      expect(r['transientError'], isFalse);
    });
  });

  test('mais jogos sem AppID do que o limite: o excedente não é liberado sem consulta', () async {
    api.lookup = (q, _) async => _game(q, tags: ['Puzzle'], launcher: 'GOG');
    final rs = await resolve([
      for (var i = 0; i < 30; i++)
        {'id': '$i', 'url': 'https://www.gog.com/en/game/g$i', 'title': 'Jogo Numero $i'},
    ]);
    expect(rs.length, 30);
    expect(rs.where((r) => r['blocked'] == false).length, 24);
    for (final r in rs.skip(24)) {
      expectFailClosed(r);
    }
  });

  test('provedor que não responde não prende a resposta', () async {
    final never = Completer<LauncherGameDto?>();
    api.lookup = (_, _) => never.future;
    final sw = Stopwatch()..start();
    final rs = await resolve([
      for (var i = 0; i < 20; i++) {...steamItem, 'id': '$i', 'appId': 1000 + i},
    ]);
    expect(sw.elapsed, lessThan(const Duration(seconds: 20)));
    rs.forEach(expectFailClosed);
  }, timeout: const Timeout(Duration(seconds: 40)));

  test('nome proibido no título da página vale mesmo se o provedor devolver outro título', () async {
    api
      ..tags = []
      ..names = ['Portal 2'];
    api.lookup = (_, _) async => _game('Portal Two', appId: 777001, tags: ['Puzzle']);
    final r = (await resolve([steamItem])).single;
    expect(r['matchType'], 'NOME');
  });

  test('tag da página em português casa com a tag guardada em inglês', () async {
    api
      ..tags = ['Strategy']
      ..canonical = {'Estratégia': 'Strategy'};
    api.lookup = (_, _) async => null;
    final r = (await resolve([
      {
        'id': 'e',
        'url': 'https://store.epicgames.com/pt-BR/p/x',
        'title': 'Jogo X',
        'siteTags': ['Estratégia'],
      },
    ])).single;
    expect(r['matchType'], 'TAG');
  });

  test('marcador de falha é o mesmo nos dois lados da ponte', () {
    final rust = File('rust/src/steam_api.rs').readAsStringSync();
    expect(rust, contains('LOOKUP_FAILED_SOURCE: &str = "lookup_failed"'));
  });
}
