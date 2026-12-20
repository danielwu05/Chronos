import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/services/adult_domain_list.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/pomodoro.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import '../support/fake_rust_api.dart';

class TestFakeRustApi extends FakeRustLibApi {
  List<SiteStatusDto>? customSites;
  FocusFiltersDto currentFilters = const FocusFiltersDto(
    blockShorts: false,
    grayscaleMode: false,
    educationalOnly: false,
    blockFeed: false,
    blockComments: false,
    blockNotifications: false,
    ytBlockShorts: false,
    ytBlockPlayables: false,
    ytEducationalMode: false,
    ytBlockSidebar: false,
    ytBlockComments: false,
    ytShowOnlyEnabled: false,
    ytShowOnlyTypes: [],
    igBlockReels: false,
    igBlockFeed: false,
    igBlockComments: false,
    ttBlockFeed: false,
    rdBlockFeed: false,
    rdBlockComments: false,
    twBlockFeed: false,
    twBlockTrends: false,
    twBlockSensitive: false,
    rdBlockNsfw: false,
    liBlockFeed: false,
    globalGrayscale: false,
    globalBlockNotifications: false,
    hudAlpha: 0.85,
    hudHideToEye: false,
    hudScale: 1.0,
    launcherFilterEnabled: false,
    launcherBlockedTags: [],
    launcherBlockedNames: [],
  );
  AdultFilterDto currentAdultFilter = const AdultFilterDto(
    enabled: false,
    useDomainList: true,
    safeSearch: true,
    logAttempts: true,
    allowlist: [],
    dnsProtection: false,
    dnsProvider: 'adguard',
    imageAi: false,
    screenAi: false,
    screenMode: 'cover',
    screenSensitivity: 'balanced',
    screenThresholdPorn: 0.50,
    screenThresholdHentai: 0.50,
    screenThresholdSexy: 0.60,
    screenThresholdCombined: 0.70,
    parentalForced: false,
    domainListSize: 1000,
  );
  final List<Map<String, String>> recordedAttempts = [];
  final List<Map<String, String>> recordedAdultAttempts = [];
  PomodoroStateDto currentPomodoroState = PomodoroStateDto(
    phase: 'OFF',
    cycle: 0,
    totalCycles: 4,
    remainingSeconds: PlatformInt64Util.from(0),
    focusMinutes: 25,
    breakMinutes: 5,
  );

  TestFakeRustApi({this.customSites, super.whitelistGroups});

  @override
  Future<PomodoroStateDto> crateApiPomodoroGetPomodoroState() async =>
      currentPomodoroState;

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => currentAdultFilter;

  @override
  Future<void> crateApiAdultLogAdultAttempt({
    required String url,
    required String kind,
  }) async {
    recordedAdultAttempts.add({'url': url, 'kind': kind});
  }

  @override
  Future<bool> crateApiSimpleRecordOpenAttempt({
    required String entity,
    required String ruleId,
    required String kind,
  }) async {
    recordedAttempts.add({'entity': entity, 'ruleId': ruleId, 'kind': kind});
    return true;
  }

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async {
    return customSites ?? await super.crateApiSimpleGetAllSiteRulesStatus();
  }

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async => currentFilters;

  @override
  Future<ActionFeedback> crateApiSimpleSetFocusFilters({
    required FocusFiltersDto filters,
  }) async {
    currentFilters = filters;
    return const ActionFeedback(success: true, message: '');
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late TestFakeRustApi fakeApi;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    fakeApi = TestFakeRustApi(
      customSites: const [
        SiteStatusDto(
          entityId: 'youtube',
          displayName: 'YouTube',
          targetType: 'SITE',
          pattern: 'youtube.com',
          dailyQuotaSeconds: 1800,
          consumedSeconds: 300,
          remainingSeconds: 1500,
          isBlocked: false,
          emergencyTokensRemaining: 3,
          isWeekend: false,
          breathSeconds: 10,
        ),
      ],
      whitelistGroups: [
        WhitelistGroupDto(
          groupId: 'w1',
          displayName: 'Estudo',
          items: jsonEncode({
            'sites': ['wikipedia.org'],
            'yt_types': ['educational', 'podcasts'],
          }),
          createdAtUtc: 1700000000,
        ),
      ],
    );
    try {
      RustLib.initMock(api: fakeApi);
    } catch (_) {}
  });

  setUp(() {
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
  });

  tearDown(() async {
    client.close(force: true);
    HttpOverrides.global = prevOverrides;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(clearToken: true, requireAuth: Platform.isAndroid);
  });

  group('WebBlockServer Extension Contract & X-Plat Endpoints', () {
    test('Responde a todos os endpoints chamados pela extensão no formato do Rust', () async {
      final started = await WebBlockServer.start(
        port: 0,
        requireAuth: false,
      );
      expect(started, isTrue);

      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

      Future<Map<String, dynamic>> getJson(String path) async {
        final req = await client.getUrl(Uri.parse('$baseUrl$path'));
        final res = await req.close();
        expect(res.statusCode, HttpStatus.ok, reason: 'GET $path falhou com status ${res.statusCode}');
        final body = await utf8.decoder.bind(res).join();
        return jsonDecode(body) as Map<String, dynamic>;
      }

      Future<Map<String, dynamic>> postJson(String path, Map<String, dynamic> payload) async {
        final req = await client.postUrl(Uri.parse('$baseUrl$path'));
        req.headers.contentType = ContentType.json;
        req.headers.set('Origin', baseUrl); // CA-1: como a extensão/página fazem de verdade
        req.write(jsonEncode(payload));
        final res = await req.close();
        expect(res.statusCode, HttpStatus.ok, reason: 'POST $path falhou com status ${res.statusCode}');
        final body = await utf8.decoder.bind(res).join();
        return jsonDecode(body) as Map<String, dynamic>;
      }

      // 1. /api/ping
      final ping = await getJson('/api/ping');
      expect(ping['pong'], isTrue);

      // 2. /api/status (com envelope completo, adultFilter, extensionUpdate e campos de breath por site)
      final status = await getJson('/api/status');
      expect(status['online'], isTrue);
      expect(status['serverVersion'], '1.2.0');
      expect(status['primaryLanguage'], isA<String>());
      expect(status['themeMode'], isA<String>());
      expect(status['uiStyle'], isA<String>());
      expect(status['extensionUpdate'], isA<Map<String, dynamic>>());
      expect(status['adultFilter'], isA<Map<String, dynamic>>());
      expect(status['nowUtc'], isA<int>());
      expect(status['sites'], isA<List>());
      final sitesList = status['sites'] as List;
      expect(sitesList.isNotEmpty, isTrue);
      final ytSite = sitesList.firstWhere((s) => s['entityId'] == 'youtube');
      expect(ytSite['breathSeconds'], 10);
      expect(ytSite['requiresBreath'], isTrue);
      expect(ytSite['breathGraceUntil'], isNull);
      expect(ytSite['counting'], isTrue);

      // 3. /api/focus-filters (GET & POST)
      final getFilters = await getJson('/api/focus-filters');
      expect(getFilters['success'], isTrue);
      expect(getFilters['focusFilters'], isA<Map<String, dynamic>>());

      final updatedFilters = await postJson('/api/focus-filters', {
        'ytBlockShorts': true,
        'ytBlockPlayables': true,
        'ytBlockComments': true,
        'ytEducationalMode': true,
        'ytBlockSidebar': true,
        'ytShowOnlyEnabled': true,
        'ytShowOnlyTypes': ['educational', 'podcasts'],
      });
      expect(updatedFilters['success'], isTrue);
      final ff = updatedFilters['focusFilters'] as Map<String, dynamic>;
      expect(ff['ytBlockShorts'], isTrue);
      expect(ff['ytBlockPlayables'], isTrue);
      expect(ff['ytBlockComments'], isTrue);
      expect(ff['ytEducationalMode'], isTrue);
      expect(ff['ytShowOnlyEnabled'], isTrue);
      expect(ff['ytShowOnlyTypes'], contains('educational'));

      // 4. /api/youtube/types
      final ytTypes = await getJson('/api/youtube/types');
      expect(ytTypes['success'], isTrue);
      expect(ytTypes['types'], isA<List>());
      expect(ytTypes['whitelistTypes'], isA<List>());
      final wlTypes = (ytTypes['whitelistTypes'] as List).cast<String>();
      expect(wlTypes, contains('educational'));
      expect(wlTypes, contains('podcasts'));

      // 5. /api/youtube/classify
      final classifyRes = await postJson('/api/youtube/classify', {
        'items': [
          {'id': 'card_1', 'videoId': 'dQw4w9WgXcQ'},
          {'id': 'card_2', 'videoId': 'abc123def45'},
        ],
      });
      expect(classifyRes['success'], isTrue);
      expect(classifyRes['results'], isA<List>());
      final results = classifyRes['results'] as List;
      expect(results.length, 2);
      expect(results[0]['id'], 'card_1');
      expect(results[0]['types'], isA<List>());
      expect(results[0]['known'], isA<bool>());

      // 6. /api/breath/complete
      final breathComplete = await postJson('/api/breath/complete', {
        'entityId': 'youtube',
        'entity': 'youtube.com',
      });
      expect(breathComplete['success'], isTrue);
      expect(breathComplete['graceUntil'], isA<int>());
      final graceUntil = breathComplete['graceUntil'] as int;

      // Status reflete graceUntil concedido
      final statusAfterBreath = await getJson('/api/status');
      final ytSiteAfterBreath = (statusAfterBreath['sites'] as List).firstWhere((s) => s['entityId'] == 'youtube');
      expect(ytSiteAfterBreath['requiresBreath'], isFalse);
      expect(ytSiteAfterBreath['breathGraceUntil'], graceUntil);

      // 7. /api/breath/give-up
      final breathGiveUp = await postJson('/api/breath/give-up', {
        'entityId': 'youtube',
        'entity': 'youtube.com',
      });
      expect(breathGiveUp['success'], isTrue);

      // Status volta a exigir breath após desistência
      final statusAfterGiveUp = await getJson('/api/status');
      final ytSiteAfterGiveUp = (statusAfterGiveUp['sites'] as List).firstWhere((s) => s['entityId'] == 'youtube');
      expect(ytSiteAfterGiveUp['requiresBreath'], isTrue);
      expect(ytSiteAfterGiveUp['breathGraceUntil'], isNull);

      // 8. /api/attempt
      final attemptRes = await postJson('/api/attempt', {
        'entityId': 'youtube',
        'entity': 'youtube.com',
        'kind': 'blocked',
      });
      expect(attemptRes['success'], isTrue);
      expect(attemptRes['recorded'], isTrue);

      // 9. /api/ext/diag
      final diagRes = await getJson('/api/ext/diag?reporter=test_suite&msg=all_ok');
      expect(diagRes['ok'], isTrue);

      // 10. /api/adult/log
      final adultLogRes = await getJson('/api/adult/log?url=https%3A%2F%2Freddit.com%2Fr%2Fnsfw&kind=reddit');
      expect(adultLogRes['ok'], isTrue);

      // 11. /api/check
      final checkRes = await getJson('/api/check?url=https%3A%2F%2Fyoutube.com%2Fwatch%3Fv%3D123');
      expect(checkRes['entityId'], 'youtube');
      expect(checkRes['breathSeconds'], 10);
      expect(checkRes['requiresBreath'], isTrue);
      expect(checkRes['counting'], isTrue);

      // 12. /api/language
      final langGet = await getJson('/api/language');
      expect(langGet['success'], isTrue);
      expect(langGet['primaryLanguage'], isA<String>());

      final langPost = await postJson('/api/language', {'primaryLanguage': 'en-US'});
      expect(langPost['success'], isTrue);

      // 13. /api/tab_closed
      final tabClosed = await getJson('/api/tab_closed');
      expect(tabClosed['success'], isTrue);

      // 14. Teste JS: passa envelope devolvido pelo WebBlockServer para o focus_filters_core.js via Node
      final envelopeJson = jsonEncode(updatedFilters);
      final nodeScript = '''
const core = require("./chronos_extension/focus_filters_core.js");
const envelope = JSON.parse(process.argv[1]);
const filters = core.normalizeFilters(envelope.focusFilters);

const cssDesktop = core.buildFocusCss(filters, "www.youtube.com");
if (!cssDesktop.includes("ytd-shorts") || !cssDesktop.includes("ytd-comments")) {
  console.error("Faltam seletores desktop de YouTube no CSS gerado");
  process.exit(1);
}

const cssMobile = core.buildFocusCss(filters, "m.youtube.com");
if (!cssMobile.includes("ytm-reel-shelf-renderer") || !cssMobile.includes("ytm-comments-entry-point")) {
  console.error("Faltam seletores mobile de YouTube no CSS gerado");
  process.exit(2);
}

console.log("JS_FILTER_TEST_OK");
''';

      final nodeRes = await Process.run('node', ['-e', nodeScript, envelopeJson]);
      expect(nodeRes.exitCode, equals(0), reason: 'Node stderr: ${nodeRes.stderr}');
      expect(nodeRes.stdout.toString(), contains('JS_FILTER_TEST_OK'));
    });

    test('WebBlockServer com token de autenticação (Android) protege todos os novos endpoints', () async {
      final token = WebBlockServer.generateSecretToken();
      final started = await WebBlockServer.start(
        port: 0,
        authToken: token,
        requireAuth: true,
      );
      expect(started, isTrue);

      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

      // Sem token -> 401
      final endpointsToTest = [
        '/api/status',
        '/api/focus-filters',
        '/api/youtube/types',
        '/api/youtube/classify',
        '/api/breath/complete',
        '/api/breath/give-up',
        '/api/attempt',
        '/api/ext/diag',
        '/api/adult/log',
      ];

      for (final path in endpointsToTest) {
        final req = await client.getUrl(Uri.parse('$baseUrl$path'));
        final res = await req.close();
        expect(res.statusCode, HttpStatus.unauthorized, reason: 'Endpoint $path deveria exigir token');
        await res.drain<void>();
      }

      // Com Bearer token -> 200
      final reqAuth = await client.getUrl(Uri.parse('$baseUrl/api/youtube/types'));
      reqAuth.headers.set('Authorization', 'Bearer $token');
      final resAuth = await reqAuth.close();
      expect(resAuth.statusCode, HttpStatus.ok);
      final body = await utf8.decoder.bind(resAuth).join();
      expect(jsonDecode(body)['success'], isTrue);
    });

    test('WebBlockServer /api/check bloqueia sites adultos e respeita exceções da allowlist', () async {
      await WebBlockServer.start(port: 0);
      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

      // 1. Filtro desligado -> não bloqueia
      fakeApi.currentAdultFilter = const AdultFilterDto(
        enabled: false,
        useDomainList: true,
        safeSearch: false,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 1000,
      );

      var req = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fwww.pornhub.com%2Fvideo'));
      var res = await req.close();
      var data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['blocked'], isFalse);

      // 2. Filtro ligado -> bloqueia com targetType ADULT
      fakeApi.currentAdultFilter = const AdultFilterDto(
        enabled: true,
        useDomainList: true,
        safeSearch: false,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 1000,
      );

      req = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fwww.pornhub.com%2Fvideo'));
      res = await req.close();
      data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['blocked'], isTrue);
      expect(data['entityId'], equals('adult_filter'));
      expect(data['targetType'], equals('ADULT'));

      // 3. Domínio adicionado à allowlist -> não bloqueia (exceção respeitada)
      fakeApi.currentAdultFilter = const AdultFilterDto(
        enabled: true,
        useDomainList: true,
        safeSearch: false,
        logAttempts: true,
        allowlist: ['pornhub.com'],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 1000,
      );

      req = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fcdn.pornhub.com%2Fstream'));
      res = await req.close();
      data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['blocked'], isFalse);
    });

    test('WebBlockServer /api/check calcula SafeSearch redirect para buscadores', () async {
      await WebBlockServer.start(port: 0);
      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

      fakeApi.currentAdultFilter = const AdultFilterDto(
        enabled: true,
        useDomainList: true,
        safeSearch: true,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 1000,
      );

      // Google search sem safe
      var req = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fwww.google.com%2Fsearch%3Fq%3Dastronomia'));
      var res = await req.close();
      var data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['blocked'], isFalse);
      expect(data['safeSearchRedirect'], equals('https://www.google.com/search?q=astronomia&safe=active'));

      // Bing search sem adlt
      req = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fwww.bing.com%2Fsearch%3Fq%3Dciencia'));
      res = await req.close();
      data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['safeSearchRedirect'], equals('https://www.bing.com/search?q=ciencia&adlt=strict'));

      // DuckDuckGo
      req = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fduckduckgo.com%2F%3Fq%3Dflutter'));
      res = await req.close();
      data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['safeSearchRedirect'], equals('https://duckduckgo.com/?q=flutter&kp=1'));

      // Já seguro -> sem safeSearchRedirect
      req = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fwww.google.com%2Fsearch%3Fq%3Dteste%26safe%3Dactive'));
      res = await req.close();
      data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['safeSearchRedirect'], isNull);

      // YouTube /results e /watch -> sem safeSearchRedirect (Modo Restrito vai via header DNR)
      expect(
        AdultDomainList.computeSafeSearchRedirect('https://www.youtube.com/results?search_query=x'),
        isNull,
      );
      expect(
        AdultDomainList.computeSafeSearchRedirect('https://www.youtube.com/watch?v=dQw4w9WgXcQ'),
        isNull,
      );
      req = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fwww.youtube.com%2Fresults%3Fsearch_query%3Dx'));
      res = await req.close();
      data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['safeSearchRedirect'], isNull);
    });

    test('WebBlockServer /api/adult/log registra tentativas com contrato Rust', () async {
      await WebBlockServer.start(port: 0);
      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

      fakeApi.recordedAdultAttempts.clear();

      // GET query parameters
      var req = await client.getUrl(Uri.parse('$baseUrl/api/adult/log?url=https%3A%2F%2Fold.reddit.com%2Fr%2Fnsfw&kind=reddit_nsfw'));
      var res = await req.close();
      expect(res.statusCode, equals(HttpStatus.ok));
      var data = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
      expect(data['ok'], isTrue);
      expect(fakeApi.recordedAdultAttempts.length, equals(1));
      expect(fakeApi.recordedAdultAttempts.first['kind'], equals('reddit_nsfw'));
      expect(fakeApi.recordedAdultAttempts.first['url'], equals('https://old.reddit.com/r/nsfw'));

      // POST JSON body
      final postReq = await client.postUrl(Uri.parse('$baseUrl/api/adult/log'));
      postReq.headers.contentType = ContentType.json;
      postReq.write(jsonEncode({'url': 'https://x.com/sensitive_post', 'kind': 'x_sensitive'}));
      final postRes = await postReq.close();
      expect(postRes.statusCode, equals(HttpStatus.ok));
      final postData = jsonDecode(await utf8.decoder.bind(postRes).join()) as Map<String, dynamic>;
      expect(postData['ok'], isTrue);
      expect(fakeApi.recordedAdultAttempts.length, equals(2));
      expect(fakeApi.recordedAdultAttempts.last['kind'], equals('x_sensitive'));
      expect(fakeApi.recordedAdultAttempts.last['url'], equals('https://x.com/sensitive_post'));
    });

    test('WebBlockServer /blocked com entity=adult_filter renderiza tela de bloqueio com título adulto', () async {
      await WebBlockServer.start(port: 0);
      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

      final req = await client.getUrl(Uri.parse('$baseUrl/blocked?entity=adult_filter&site=pornhub.com&url=https%3A%2F%2Fpornhub.com'));
      final res = await req.close();
      expect(res.statusCode, equals(HttpStatus.ok));
      final html = await utf8.decoder.bind(res).join();
      expect(html, contains('Conteúdo adulto'));
      expect(html, contains('Filtro +18'));
    });

    test('BLOCK-PAGE: página /blocked tem "Voltar" que pula o site bloqueado no histórico', () async {
      await WebBlockServer.start(port: 0);
      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';
      final req = await client.getUrl(Uri.parse('$baseUrl/blocked?entity=qa&site=example.com&url=https%3A%2F%2Fexample.com'));
      final res = await req.close();
      final html = await utf8.decoder.bind(res).join();
      expect(html, contains('id="btn-back"'));
      expect(html, contains('chronosGoBack'));
      expect(html, contains('history.go(-steps)'));
      expect(html, contains('leaveToPrevious(viaNav ? 2 : 1)'));
      expect(html, contains('via=nav(&|\$)'));
      expect(html, contains("addEventListener('pagehide'"));
      expect(html, contains('<title>Site Indisponível - Chronos</title>'));
      expect(html, contains('/api/check?from=blockpage&url='));
    });

    test('BLOCK-PAGE: consulta da página (/api/check?from=blockpage) não vira "aba ativa"', () async {
      await WebBlockServer.start(port: 0);
      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';
      final tabFile = File(Platform.isLinux
          ? '/tmp/chronos_active_tab.json'
          : '${Directory.systemTemp.path}${Platform.pathSeparator}chronos_active_tab.json');
      const marker = 'https://bloqueado-marcador-qa.example/';
      final req = await client.getUrl(Uri.parse('$baseUrl/api/check?from=blockpage&url=${Uri.encodeQueryComponent(marker)}'));
      await (await req.close()).drain<void>();
      final content = tabFile.existsSync() ? tabFile.readAsStringSync() : '';
      expect(content, isNot(contains('bloqueado-marcador-qa')));
    });

    test('EXT-W5: /api/status registra navegador conectado e /blocked nunca manda para about:blank', () async {
      WebBlockServer.clearConnectedBrowsersForTest();
      fakeApi.recordedExtensionHeartbeats.clear();
      await WebBlockServer.start(port: 0, requireAuth: false);
      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

      final statusReq = await client.getUrl(
        Uri.parse('$baseUrl/api/status?browser=edge&ver=1.1.200&reporter=r1'),
      );
      final statusRes = await statusReq.close();
      expect(statusRes.statusCode, equals(HttpStatus.ok));
      await statusRes.drain<void>();

      expect(WebBlockServer.isBrowserExtensionConnected('edge'), isTrue);
      expect(WebBlockServer.isBrowserExtensionConnected('chrome'), isFalse);
      expect(
        fakeApi.recordedExtensionHeartbeats,
        contains(equals({'browser': 'edge', 'version': '1.1.200'})),
      );

      final blockedReq = await client.getUrl(
        Uri.parse('$baseUrl/blocked?entity=qa&site=example.com&url=https%3A%2F%2Fexample.com&via=nav'),
      );
      final blockedRes = await blockedReq.close();
      final html = await utf8.decoder.bind(blockedRes).join();
      expect(html, isNot(contains('about:blank')));

      // Execute inline <script> from /blocked in Node to confirm it never sets location to about:blank
      // and does not auto-bounce when coming from /blocked or with short history.
      final match = RegExp(r'<script>([\s\S]*?)</script>').firstMatch(html);
      expect(match, isNotNull);
      final inlineJs = match!.group(1)!;
      final nodeCheck = '''
const vm = require("vm");
const assert = require("assert");
const store = new Map();
const historyCalls = [];
function runBlockPage(referrer) {
  const pagehideHandlers = [];
  const ctx = {
    location: {
      search: "?entity=qa&site=example.com&url=https%3A%2F%2Fexample.com&via=nav",
      origin: "http://127.0.0.1:${WebBlockServer.port}",
      replace: (u) => { throw new Error("must not replace location: " + u); },
      reload: () => {},
    },
    document: {
      referrer,
      getElementById: () => null,
    },
    history: {
      length: 2,
      go: (n) => historyCalls.push(n),
    },
    performance: { getEntriesByType: () => [{ type: "navigate" }] },
    sessionStorage: {
      getItem: (k) => store.has(k) ? store.get(k) : null,
      setItem: (k, v) => store.set(k, String(v)),
      removeItem: (k) => store.delete(k),
    },
    window: null,
    fetch: async () => ({ json: async () => ({}) }),
    setInterval: () => 0,
    setTimeout,
    encodeURIComponent,
    Date,
    JSON,
  };
  ctx.window = ctx;
  ctx.addEventListener = (ev, fn) => { if (ev === "pagehide") pagehideHandlers.push(fn); };
  vm.runInNewContext(${jsonEncode(inlineJs)}, ctx);
  return { ctx, pagehideHandlers };
}
// Simulate clicking Voltar when history.length <= 2 (no previous page): stays on /blocked, no about:blank
const first = runBlockPage("");
first.ctx.chronosGoBack();
assert.strictEqual(historyCalls.length, 0);
// Simulate pagehide followed by another /blocked load from /blocked referrer: must not bounce
first.pagehideHandlers.forEach((fn) => fn());
runBlockPage("http://127.0.0.1:${WebBlockServer.port}/blocked?entity=qa");
assert.strictEqual(historyCalls.length, 0);
assert.strictEqual(store.has("chronosBlockedLeftAt"), false);
console.log("NO_ABOUT_BLANK_OK");
''';
      final res = await Process.run('node', ['-e', nodeCheck]);
      expect(res.exitCode, equals(0), reason: 'stderr: ${res.stderr}\nstdout: ${res.stdout}');
      expect(res.stdout.toString(), contains('NO_ABOUT_BLANK_OK'));
    });

    test('BP-a: /blocked mostra host em "O site ..." e nome do grupo em "Regra ativa" tanto via extensão quanto via=nav', () async {
      final prevSites = fakeApi.customSites;
      fakeApi.customSites = const [
        SiteStatusDto(
          entityId: 'parental_win',
          displayName: 'Parental Win',
          targetType: 'GROUP',
          pattern: '{"sites":["example.com"]}',
          dailyQuotaSeconds: 1800,
          consumedSeconds: 1800,
          remainingSeconds: 0,
          isBlocked: true,
          emergencyTokensRemaining: 2,
          isWeekend: false,
          breathSeconds: 0,
        ),
      ];
      try {
        await WebBlockServer.start(port: 0, requireAuth: false);
        final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

        for (final path in [
          '/blocked?entity=parental_win&site=example.com&url=https%3A%2F%2Fexample.com&via=nav',
          '/blocked?entity=parental_win&site=example.com&rule=Parental%20Win&url=https%3A%2F%2Fwww.example.com%2F',
        ]) {
          final req = await client.getUrl(Uri.parse('$baseUrl$path'));
          final res = await req.close();
          expect(res.statusCode, equals(HttpStatus.ok));
          final html = await utf8.decoder.bind(res).join();
          expect(html, contains('O site <span class="site-target">example.com</span>'));
          expect(html, isNot(contains('O site <span class="site-target">Parental Win</span>')));
          expect(html, contains('Regra ativa:'));
          expect(html, contains('Parental Win'));
        }
      } finally {
        fakeApi.customSites = prevSites;
      }
    });

    test('BP-FOCUS: /api/check com foco ativo devolve blockReason:"focus" + focusEndsAt e /blocked mostra selo/hora sem token', () async {
      final prevSites = fakeApi.customSites;
      final prevPomo = fakeApi.currentPomodoroState;
      fakeApi.customSites = const [
        SiteStatusDto(
          entityId: 'ex_focus',
          displayName: 'Example',
          targetType: 'SITE',
          pattern: 'example.org',
          dailyQuotaSeconds: 1800,
          consumedSeconds: 1,
          remainingSeconds: 1799,
          isBlocked: true,
          emergencyTokensRemaining: 2,
          isWeekend: false,
          breathSeconds: 0,
        ),
      ];
      fakeApi.currentPomodoroState = PomodoroStateDto(
        phase: 'FOCUS',
        cycle: 1,
        totalCycles: 4,
        remainingSeconds: PlatformInt64Util.from(1500),
        focusMinutes: 25,
        breakMinutes: 5,
      );
      try {
        await WebBlockServer.start(port: 0, requireAuth: false);
        final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

        // 1. /api/check durante foco ativo -> blockReason:"focus" e focusEndsAt
        final nowSec = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
        final chkReq = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fexample.org%2F'));
        final chkRes = await chkReq.close();
        final chkJson = jsonDecode(await utf8.decoder.bind(chkRes).join()) as Map<String, dynamic>;
        expect(chkJson['blocked'], isTrue);
        expect(chkJson['blockReason'], 'focus');
        expect(chkJson['focusEndsAt'], isA<int>());
        expect((chkJson['focusEndsAt'] as int) - (nowSec + 1500), inInclusiveRange(-5, 5));

        // 2. /blocked com reason=focus e sem reason (foco ativo ao montar) -> selo, texto, hora do fim, sem token, mantém BP-8
        for (final path in [
          '/blocked?entity=ex_focus&site=example.org&reason=focus&url=https%3A%2F%2Fexample.org%2F',
          '/blocked?entity=ex_focus&site=example.org&url=https%3A%2F%2Fexample.org%2F',
        ]) {
          final req = await client.getUrl(Uri.parse('$baseUrl$path'));
          final res = await req.close();
          final html = await utf8.decoder.bind(res).join();
          expect(html, contains('Modo Foco (Pomodoro)'), reason: path);
          expect(html, contains('fica bloqueado até o fim do foco'), reason: path);
          expect(html, contains('(fim do foco)'), reason: path);
          expect(html, isNot(contains('id="btn-token"')), reason: path);
          expect(html.split('<script>').first, isNot(contains('Usar Token de Emergência')), reason: path);
          expect(html, isNot(contains('Amanhã à meia-noite')), reason: path);
          expect(html, contains('/api/check?from=blockpage&url='), reason: path);
        }

        // 3. Foco termina -> /api/check?from=blockpage libera (BP-8)
        fakeApi.currentPomodoroState = PomodoroStateDto(
          phase: 'OFF',
          cycle: 0,
          totalCycles: 4,
          remainingSeconds: PlatformInt64Util.from(0),
          focusMinutes: 25,
          breakMinutes: 5,
        );
        fakeApi.customSites = const [
          SiteStatusDto(
            entityId: 'ex_focus',
            displayName: 'Example',
            targetType: 'SITE',
            pattern: 'example.org',
            dailyQuotaSeconds: 1800,
            consumedSeconds: 1,
            remainingSeconds: 1799,
            isBlocked: false,
            emergencyTokensRemaining: 2,
            isWeekend: false,
            breathSeconds: 0,
          ),
        ];
        final endReq = await client.getUrl(Uri.parse('$baseUrl/api/check?from=blockpage&url=https%3A%2F%2Fexample.org%2F'));
        final endRes = await endReq.close();
        final endJson = jsonDecode(await utf8.decoder.bind(endRes).join()) as Map<String, dynamic>;
        expect(endJson['blocked'], isFalse);

        // 4. Sem foco e cota esgotada -> regressão para quota + token
        fakeApi.customSites = const [
          SiteStatusDto(
            entityId: 'ex_focus',
            displayName: 'Example',
            targetType: 'SITE',
            pattern: 'example.org',
            dailyQuotaSeconds: 1800,
            consumedSeconds: 1800,
            remainingSeconds: 0,
            isBlocked: true,
            emergencyTokensRemaining: 2,
            isWeekend: false,
            breathSeconds: 0,
          ),
        ];
        final qReq = await client.getUrl(Uri.parse('$baseUrl/api/check?url=https%3A%2F%2Fexample.org%2F'));
        final qRes = await qReq.close();
        final qJson = jsonDecode(await utf8.decoder.bind(qRes).join()) as Map<String, dynamic>;
        expect(qJson['blocked'], isTrue);
        expect(qJson.containsKey('blockReason'), isFalse);
        expect(qJson.containsKey('focusEndsAt'), isFalse);

        final qHtmlReq = await client.getUrl(Uri.parse('$baseUrl/blocked?entity=ex_focus&site=example.org&url=https%3A%2F%2Fexample.org%2F'));
        final qHtmlRes = await qHtmlReq.close();
        final qHtml = await utf8.decoder.bind(qHtmlRes).join();
        expect(qHtml, contains('Limite de Tempo Esgotado'));
        expect(qHtml, contains('Amanhã à meia-noite'));
        expect(qHtml, contains('id="btn-token"'));
      } finally {
        fakeApi.customSites = prevSites;
        fakeApi.currentPomodoroState = prevPomo;
      }
    });
  });
}
