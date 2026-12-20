import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _Sec1FakeRustApi extends FakeRustLibApi {
  ActionFeedback nextCompleteBreathFeedback =
      const ActionFeedback(success: true, message: '');
  final List<String> startedBreathEntities = [];

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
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
        screenThresholdPorn: 0.5,
        screenThresholdHentai: 0.5,
        screenThresholdSexy: 0.6,
        screenThresholdCombined: 0.7,
        parentalForced: false,
        domainListSize: 1000,
      );

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async => const [
        SiteStatusDto(
          entityId: 'yt_sec1',
          displayName: 'YouTube',
          targetType: 'SITE',
          pattern: 'youtube.com',
          dailyQuotaSeconds: 1800,
          consumedSeconds: 300,
          remainingSeconds: 1500,
          isBlocked: false,
          emergencyTokensRemaining: 2,
          isWeekend: false,
          breathSeconds: 30,
        ),
      ];

  @override
  Future<ActionFeedback> crateApiSimpleConsumeEmergencyToken({
    required String entityId,
  }) async =>
      const ActionFeedback(success: true, message: '');

  @override
  Future<List<SteamTagSuggestionDto>> crateApiSimpleSearchSteamTagsAutocomplete({
    required String query,
    String? lang,
  }) async =>
      const [];

  @override
  Future<ActionFeedback> crateApiSimpleSetFocusFilters({
    required FocusFiltersDto filters,
  }) async =>
      const ActionFeedback(success: true, message: '');

  @override
  Future<ActionFeedback> crateApiSimpleCompleteBreathPrompt({
    required String entityId,
    String? entity,
  }) async =>
      nextCompleteBreathFeedback;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late _Sec1FakeRustApi fakeApi;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    fakeApi = _Sec1FakeRustApi();
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    fakeApi.nextCompleteBreathFeedback =
        const ActionFeedback(success: true, message: '');
    fakeApi.startedBreathEntities.clear();
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
  });

  tearDown(() async {
    client.close(force: true);
    HttpOverrides.global = prevOverrides;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(
      clearToken: true,
      requireAuth: Platform.isAndroid,
    );
  });

  Future<({int status, String? allowOrigin, String body})> sendHttp(
    String method,
    String baseUrl,
    String path, {
    String? origin,
    Map<String, dynamic>? jsonBody,
    Map<String, String>? extraHeaders,
    bool sseHeadersOnly = false,
  }) async {
    if (sseHeadersOnly) {
      final uri = Uri.parse('$baseUrl$path');
      final socket = await Socket.connect(uri.host, uri.port);
      final buf = StringBuffer()
        ..write('$method ${uri.path}${uri.hasQuery ? '?${uri.query}' : ''} HTTP/1.1\r\n')
        ..write('Host: ${uri.host}:${uri.port}\r\n')
        ..write('Connection: close\r\n');
      if (origin != null) {
        buf.write('Origin: $origin\r\n');
      }
      extraHeaders?.forEach((k, v) => buf.write('$k: $v\r\n'));
      buf.write('\r\n');
      socket.write(buf.toString());
      await socket.flush();
      final bytes = <int>[];
      await for (final chunk in socket.timeout(const Duration(seconds: 2))) {
        bytes.addAll(chunk);
        final text = utf8.decode(bytes, allowMalformed: true);
        if (text.contains('\r\n\r\n')) {
          break;
        }
      }
      await socket.close();
      final text = utf8.decode(bytes, allowMalformed: true);
      final head = text.split('\r\n\r\n').first;
      final lines = head.split('\r\n');
      final status = int.parse(lines.first.split(' ')[1]);
      String? allowOrigin;
      for (final line in lines.skip(1)) {
        final idx = line.indexOf(':');
        if (idx > 0 &&
            line.substring(0, idx).trim().toLowerCase() ==
                'access-control-allow-origin') {
          allowOrigin = line.substring(idx + 1).trim();
        }
      }
      return (status: status, allowOrigin: allowOrigin, body: '');
    }

    final req = await client.openUrl(method, Uri.parse('$baseUrl$path'));
    if (origin != null) {
      req.headers.set('Origin', origin);
    }
    extraHeaders?.forEach((k, v) => req.headers.set(k, v));
    if (jsonBody != null) {
      req.headers.contentType = ContentType.json;
      req.write(jsonEncode(jsonBody));
    }
    final res = await req.close();
    final body = await utf8.decoder.bind(res).join();
    return (
      status: res.statusCode,
      allowOrigin: res.headers.value('access-control-allow-origin'),
      body: body,
    );
  }

  test('SEC-1: WebBlockServer rejeita origens não permitidas (403) e reflete só origens válidas sem *', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final port = WebBlockServer.port;
    final baseUrl = 'http://127.0.0.1:$port';

    const chromeOrigin = 'chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi';
    const firefoxOrigin = 'moz-extension://x';
    final ownOrigin = 'http://127.0.0.1:$port';

    final routes = <({
      String method,
      String path,
      Map<String, dynamic>? body,
      bool sse,
    })>[
      (method: 'POST', path: '/api/emergency-token?entityId=yt_sec1', body: {'entityId': 'yt_sec1'}, sse: false),
      (method: 'POST', path: '/api/breath/start', body: {'entityId': 'yt_sec1'}, sse: false),
      (method: 'POST', path: '/api/breath/complete', body: {'entityId': 'yt_sec1', 'entity': 'youtube.com'}, sse: false),
      (method: 'POST', path: '/api/breath/give-up', body: {'entityId': 'yt_sec1', 'entity': 'youtube.com'}, sse: false),
      (method: 'POST', path: '/api/attempt', body: {'entityId': 'yt_sec1', 'entity': 'youtube.com', 'kind': 'blocked'}, sse: false),
      (method: 'GET', path: '/api/tab_closed', body: null, sse: false),
      (method: 'POST', path: '/api/pill/settings', body: {'autoHideFullscreen': true}, sse: false),
      (method: 'POST', path: '/api/pill/app-visible', body: {'visible': true}, sse: false),
      (method: 'POST', path: '/api/adult/log', body: {'url': 'https://reddit.com/r/nsfw', 'kind': 'reddit'}, sse: false),
      (method: 'POST', path: '/api/nudge', body: null, sse: false),
      (method: 'GET', path: '/api/ext/diag?reporter=test&msg=ok', body: null, sse: false),
      (method: 'POST', path: '/api/focus-filters', body: <String, dynamic>{}, sse: false),
      (method: 'POST', path: '/api/language', body: {'primaryLanguage': 'pt-BR'}, sse: false),
      (method: 'GET', path: '/api/check?url=https%3A%2F%2Fyoutube.com', body: null, sse: false),
      (method: 'GET', path: '/api/status', body: null, sse: false),
      (method: 'GET', path: '/api/events', body: null, sse: true),
      (method: 'GET', path: '/api/focus-filters', body: null, sse: false),
      (method: 'GET', path: '/api/youtube/types', body: null, sse: false),
      (method: 'POST', path: '/api/youtube/classify', body: {'items': <dynamic>[]}, sse: false),
      (method: 'GET', path: '/api/launchers/tags', body: null, sse: false),
      (method: 'GET', path: '/api/launchers/autocomplete?kind=tag&q=acao', body: null, sse: false),
      (method: 'POST', path: '/api/launchers/resolve', body: {'items': <dynamic>[]}, sse: false),
    ];

    for (final r in routes) {
      for (final badOrigin in [
        'https://evil.example',
        'null',
        'http://127.0.0.1:9999',
        'chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
        'chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf',
      ]) {
        final res = await sendHttp(
          r.method,
          baseUrl,
          r.path,
          origin: badOrigin,
          jsonBody: r.body,
          sseHeadersOnly: r.sse,
        );
        expect(res.status, HttpStatus.forbidden,
            reason: '${r.method} ${r.path} com Origin $badOrigin deve retornar 403');
        expect(res.allowOrigin, isNull,
            reason: '${r.method} ${r.path} com Origin $badOrigin não deve emitir Allow-Origin');
      }

      final noOrigin = await sendHttp(
        r.method,
        baseUrl,
        r.path,
        jsonBody: r.body,
        sseHeadersOnly: r.sse,
      );
      // CA-1 W (15/12): rotas que liberam tempo exigem Origin confiável no desktop (paridade com o Rust).
      final needsOrigin = WebBlockServer.routeRequiresOrigin(r.path.split('?').first);
      expect(noOrigin.status, needsOrigin ? HttpStatus.forbidden : HttpStatus.ok,
          reason: '${r.method} ${r.path} sem Origin: ${needsOrigin ? '403 (CA-1)' : 'deve funcionar'}');
      expect(noOrigin.allowOrigin, isNull,
          reason: '${r.method} ${r.path} sem Origin não deve emitir Allow-Origin: *');

      for (final goodOrigin in [chromeOrigin, firefoxOrigin, ownOrigin]) {
        final okRes = await sendHttp(
          r.method,
          baseUrl,
          r.path,
          origin: goodOrigin,
          jsonBody: r.body,
          sseHeadersOnly: r.sse,
        );
        expect(okRes.status, HttpStatus.ok,
            reason: '${r.method} ${r.path} com Origin $goodOrigin deve funcionar');
        expect(okRes.allowOrigin, equals(goodOrigin));
      }
    }

    for (final path in ['/api/emergency-token', '/api/breath/complete', '/api/check']) {
      for (final badOrigin in ['https://evil.example', 'null']) {
        final pre = await sendHttp('OPTIONS', baseUrl, path, origin: badOrigin);
        expect(pre.status, HttpStatus.forbidden);
        expect(pre.allowOrigin, isNull);
      }
      for (final goodOrigin in [chromeOrigin, firefoxOrigin, ownOrigin]) {
        final pre = await sendHttp('OPTIONS', baseUrl, path, origin: goodOrigin);
        expect(pre.status, HttpStatus.noContent);
        expect(pre.allowOrigin, equals(goodOrigin));
      }
    }
  });

  test('SEC-1: Android token continua exigido com origem válida e origem ruim continua 403 mesmo com token', () async {
    final token = WebBlockServer.generateSecretToken();
    expect(
      await WebBlockServer.start(port: 0, authToken: token, requireAuth: true),
      isTrue,
    );
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final badWithToken = await sendHttp(
      'POST',
      baseUrl,
      '/api/emergency-token?entityId=yt_sec1',
      origin: 'https://evil.example',
      extraHeaders: {'Authorization': 'Bearer $token'},
      jsonBody: {'entityId': 'yt_sec1'},
    );
    expect(badWithToken.status, HttpStatus.forbidden);

    final firefoxNoToken = await sendHttp(
      'GET',
      baseUrl,
      '/api/check?url=https%3A%2F%2Fyoutube.com',
      origin: 'moz-extension://x',
    );
    expect(firefoxNoToken.status, HttpStatus.unauthorized);

    final firefoxWithToken = await sendHttp(
      'GET',
      baseUrl,
      '/api/check?url=https%3A%2F%2Fyoutube.com',
      origin: 'moz-extension://x',
      extraHeaders: {'Authorization': 'Bearer $token'},
    );
    expect(firefoxWithToken.status, HttpStatus.ok);
    expect(firefoxWithToken.allowOrigin, equals('moz-extension://x'));
  });

  test('SEC-1: WebBlockServer recusa respiro se núcleo recusar (sem gravar grace local)', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    fakeApi.nextCompleteBreathFeedback =
        const ActionFeedback(success: false, message: 'Aguarde o fim do respiro.');

    final completeRes = await sendHttp(
      'POST',
      baseUrl,
      '/api/breath/complete',
      origin: 'chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi',
      jsonBody: {'entityId': 'yt_sec1', 'entity': 'youtube.com'},
    );
    expect(completeRes.status, HttpStatus.ok);
    final payload = jsonDecode(completeRes.body) as Map<String, dynamic>;
    expect(payload['success'], isFalse);
    expect(payload.containsKey('graceUntil'), isFalse);

    final checkRes = await sendHttp(
      'GET',
      baseUrl,
      '/api/check?url=https%3A%2F%2Fyoutube.com',
      origin: 'chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi',
    );
    final checkJson = jsonDecode(checkRes.body) as Map<String, dynamic>;
    expect(checkJson['requiresBreath'], isTrue);
    expect(checkJson['breathGraceUntil'], isNull);
  });

  test('SEC-1: Extensões Chrome e Firefox enviam origem da extensão, registram início do respiro e não forjam grace', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final port = WebBlockServer.port;

    expect(
      File('chronos_extension/breath.js').readAsStringSync(),
      File('chronos_extension_firefox/breath.js').readAsStringSync(),
      reason: 'breath.js deve estar idêntico entre Chrome e Firefox',
    );

    final whichNode = await Process.run('which', ['node']);
    if (whichNode.exitCode != 0) return;

    final script = '''
const assert = require('assert');
const fs = require('fs');
const vm = require('vm');
const http = require('http');

async function testBackground(bgPath, extOrigin) {
  const code = fs.readFileSync(bgPath, 'utf8');
  const listeners = [];
  const sentFetches = [];
  const storageData = {};

  function makeChrome() {
    const noop = () => {};
    return {
      runtime: {
        id: 'jmbcpjljbgjabggbblfajojeahficjgi',
        lastError: null,
        getURL: (p) => extOrigin + '/' + p,
        onMessage: { addListener: (fn) => listeners.push(fn) },
        onInstalled: { addListener: noop },
        onStartup: { addListener: noop },
        sendMessage: () => Promise.resolve(),
      },
      storage: {
        local: {
          get: (_keys, cb) => cb && cb(storageData),
          set: (obj, cb) => { Object.assign(storageData, obj); if (cb) cb(); },
          remove: noop,
        },
        session: {
          get: (_keys, cb) => cb && cb({}),
          set: noop,
          remove: noop,
        },
      },
      tabs: {
        query: (_q, cb) => cb && cb([]),
        onActivated: { addListener: noop },
        onUpdated: { addListener: noop },
        onRemoved: { addListener: noop },
        sendMessage: () => Promise.resolve(),
      },
      windows: { onFocusChanged: { addListener: noop }, onRemoved: { addListener: noop } },
      webNavigation: {
        onBeforeNavigate: { addListener: noop },
        onHistoryStateUpdated: { addListener: noop },
        onCommitted: { addListener: noop },
      },
      alarms: { create: noop, onAlarm: { addListener: noop } },
      action: { setBadgeText: noop, setBadgeBackgroundColor: noop },
    };
  }

  const sandbox = {
    console,
    URL,
    URLSearchParams,
    TextDecoder,
    AbortController,
    setTimeout: () => 0,
    clearTimeout: () => {},
    setInterval: () => 0,
    clearInterval: () => {},
    importScripts: () => {},
    chrome: makeChrome(),
    ChronosFocusCore: {
      normalizeFilters: (f) => f || {},
      buildFocusCss: () => '',
      DEFAULT_FOCUS_FILTERS: {},
    },
    fetch: (url, opts = {}) => {
      sentFetches.push({ url, origin: extOrigin, opts });
      return new Promise((resolve, reject) => {
        const u = new URL(url.replace('127.0.0.1:4545', '127.0.0.1:$port').replace('127.0.0.1:5545', '127.0.0.1:$port'));
        const req = http.request({
          hostname: u.hostname,
          port: u.port,
          path: u.pathname + u.search,
          method: opts.method || 'GET',
          agent: false,
          headers: Object.assign({}, opts.headers || {}, { Origin: extOrigin, Connection: 'close' }),
        }, (res) => {
          const chunks = [];
          res.on('data', (c) => chunks.push(c));
          res.on('end', () => {
            const text = Buffer.concat(chunks).toString('utf8');
            sentFetches.push({
              url,
              origin: extOrigin,
              status: res.statusCode,
              allowOrigin: res.headers['access-control-allow-origin'] || null,
            });
            resolve({
              ok: res.statusCode >= 200 && res.statusCode < 300,
              status: res.statusCode,
              headers: { get: (k) => res.headers[k.toLowerCase()] || null },
              json: async () => JSON.parse(text),
              text: async () => text,
            });
          });
        });
        req.on('error', reject);
        if (opts.body) req.write(opts.body);
        req.end();
      });
    },
  };
  sandbox.globalThis = sandbox;
  vm.runInNewContext(code, sandbox);

  const onMsg = listeners[0];
  assert.ok(onMsg, 'onMessage listener registered in ' + bgPath);

  // Test CHRONOS_BREATH_START sends POST /api/breath/start with extension Origin and gets 200 + echoed Origin
  const startResp = await new Promise((resolve) => {
    onMsg({ type: 'CHRONOS_BREATH_START', entityId: 'yt_sec1', entity: 'youtube.com' }, {}, resolve);
  });
  assert.strictEqual(startResp.success, true);
  const startCall = sentFetches.find((f) => f.url.endsWith('/api/breath/start') && f.status === 200);
  assert.ok(startCall, 'expected 200 from /api/breath/start');
  assert.strictEqual(startCall.allowOrigin, extOrigin);

  // Test CHRONOS_BREATH_COMPLETE does NOT grant cachedSites grace when server refuses
  const completeRefused = await new Promise((resolve) => {
    onMsg({ type: 'CHRONOS_BREATH_COMPLETE', entityId: 'yt_sec1', entity: 'youtube.com' }, {}, resolve);
  });
  assert.strictEqual(completeRefused.success, false);
}

(async () => {
  await testBackground('./chronos_extension/background.js', 'chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi');
  await testBackground('./chronos_extension_firefox/background.js', 'moz-extension://12345678-1234-1234-1234-123456789abc');
  console.log('EXT_ORIGIN_AND_BREATH_OK');
  process.exit(0);
})().catch((e) => { console.error(e); process.exit(1); });
''';

    fakeApi.nextCompleteBreathFeedback =
        const ActionFeedback(success: false, message: 'Aguarde o fim do respiro.');

    final res = await Process.run('node', ['-e', script]);
    expect(res.exitCode, equals(0), reason: 'stderr: ${res.stderr}\nstdout: ${res.stdout}');
    expect(res.stdout.toString(), contains('EXT_ORIGIN_AND_BREATH_OK'));
  });

  test('SEC-1 Rodada 2 (Testes 7 e 8): ID fixo e ID registrado aceitos; cpcdmnfkdoafiocpgeiilpgiehlonpmf 403; Firefox inalterado', () async {
    WebBlockServer.clearRegisteredChromeExtensionIdsForTest();
    addTearDown(WebBlockServer.clearRegisteredChromeExtensionIdsForTest);

    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final fixedOk = await sendHttp(
      'GET',
      baseUrl,
      '/api/status',
      origin: 'chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi',
    );
    expect(fixedOk.status, HttpStatus.ok);
    expect(fixedOk.allowOrigin, equals('chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi'));

    final edgeVmBad = await sendHttp(
      'GET',
      baseUrl,
      '/api/status',
      origin: 'chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf',
    );
    expect(edgeVmBad.status, HttpStatus.forbidden);
    expect(edgeVmBad.allowOrigin, isNull);

    final ffOk = await sendHttp(
      'GET',
      baseUrl,
      '/api/status',
      origin: 'moz-extension://9a8b7c6d-1234-5678-9abc-def012345678',
    );
    expect(ffOk.status, HttpStatus.ok);
    expect(ffOk.allowOrigin, equals('moz-extension://9a8b7c6d-1234-5678-9abc-def012345678'));

    // ID registrado explicitamente (ex.: fallback CRX3 quando .pem ausente) é aceito,
    // mas outros IDs desconhecidos continuam 403.
    const fallbackId = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
    WebBlockServer.registerChromeExtensionId(fallbackId);
    final registeredOk = await sendHttp(
      'GET',
      baseUrl,
      '/api/status',
      origin: 'chrome-extension://$fallbackId',
    );
    expect(registeredOk.status, HttpStatus.ok);
    expect(registeredOk.allowOrigin, equals('chrome-extension://$fallbackId'));

    final stillBad = await sendHttp(
      'GET',
      baseUrl,
      '/api/status',
      origin: 'chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf',
    );
    expect(stillBad.status, HttpStatus.forbidden);
  });
}
