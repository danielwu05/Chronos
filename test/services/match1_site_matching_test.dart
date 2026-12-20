import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show ExternalLibrary;
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late Directory tmpDir;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() async {
    final libPath = Platform.isWindows
        ? 'rust/target/debug/rust_lib_chronos_app.dll'
        : 'rust/target/debug/librust_lib_chronos_app.so';
    if (!File(libPath).existsSync()) {
      fail(
        'Biblioteca nativa ausente: $libPath. '
        'Rode `cargo build --manifest-path rust/Cargo.toml --lib` antes de `flutter test`.',
      );
    }
    await RustLib.init(externalLibrary: ExternalLibrary.open(libPath));
    setChronosProfile(dev: true);
    tmpDir = Directory.systemTemp.createTempSync('chronos_match1_dart_');
    final ok = await setupDatabase(appDataDir: tmpDir.path);
    expect(ok, isTrue);

    await saveWhitelistGroup(
      groupId: 'wl_match1',
      displayName: 'Estudos',
      items: jsonEncode({
        'apps': [
          {'name': 'Code', 'exec': 'code'},
        ],
        'sites': ['github.com'],
      }),
    );

    Future<void> addBlockedSite(String id, String pattern, {String type = 'SITE'}) async {
      await saveRule(
        entityId: id,
        displayName: id,
        dailyQuotaSeconds: 0,
        mode: 'SELF_CONTROL',
        targetType: type,
        pattern: pattern,
      );
      await toggleEntityBlock(entityId: id, blocked: true);
    }

    await addBlockedSite('x_rule', 'x.com');
    await addBlockedSite('ex_rule', 'example.org');
    await addBlockedSite('rd_rule', 'reddit.com');
    await addBlockedSite('yt_shorts', 'youtube.com/shorts');
    await addBlockedSite('kw_reels', 'reels', type: 'KEYWORD');
    await addBlockedSite('idn_rule', 'münchen.de');
    await addBlockedSite('puny_rule', 'xn--bcher-kva.example');
    await addBlockedSite(
      'code_grp',
      jsonEncode({
        'apps': [
          {'name': 'Code', 'exec': 'code'},
        ],
        'sites': <String>[],
      }),
      type: 'GROUP',
    );
  });

  tearDownAll(() async {
    try {
      await tmpDir.delete(recursive: true);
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
  });

  Future<Map<String, dynamic>> checkUrl(
    String url, {
    String title = '',
  }) async {
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';
    final uri = Uri.parse('$baseUrl/api/check').replace(
      queryParameters: {'url': url, 'title': title},
    );
    final req = await client.getUrl(uri);
    final res = await req.close();
    expect(res.statusCode, HttpStatus.ok);
    final body = await utf8.decoder.bind(res).join();
    return jsonDecode(body) as Map<String, dynamic>;
  }

  test('MATCH-1 Dart WebBlockServer /api/check usa núcleo sem substring bypass', () async {
    final started = await WebBlockServer.start(port: 0, requireAuth: false);
    expect(started, isTrue);

    // Permitido github.com
    var res = await checkUrl('https://www.reddit.com/r/pics?r=github.com');
    expect(res['whitelisted'], isNot(true));
    expect(res['blocked'], isTrue);
    expect(res['entityId'], equals('rd_rule'));

    res = await checkUrl('https://news.ycombinator.com/item?id=1', title: 'Why github.com matters');
    expect(res['whitelisted'], isNot(true));

    res = await checkUrl('https://gist.github.com/user');
    expect(res['whitelisted'], isTrue);
    expect(res['blocked'], isFalse);

    res = await checkUrl('HTTPS://WWW.GITHUB.COM.:8443/user');
    expect(res['whitelisted'], isTrue);

    res = await checkUrl('https://github.com.evil.io/login');
    expect(res['whitelisted'], isNot(true));

    // Regra x.com
    for (final safeUrl in [
      'https://netflix.com/browse',
      'https://dropbox.com/home',
      'https://box.com/files',
    ]) {
      res = await checkUrl(safeUrl);
      expect(res['blocked'], isFalse, reason: safeUrl);
    }
    for (final blockedX in ['https://x.com/home', 'https://m.x.com/home']) {
      res = await checkUrl(blockedX);
      expect(res['blocked'], isTrue, reason: blockedX);
      expect(res['entityId'], equals('x_rule'), reason: blockedX);
    }

    // Regra example.org
    res = await checkUrl('https://myexample.org/page');
    expect(res['blocked'], isFalse);

    // Regra reddit.com
    res = await checkUrl('https://news.ycombinator.com/', title: 'Notícia sobre reddit.com hoje');
    expect(res['blocked'], isFalse);

    res = await checkUrl('https://www.google.com/search?q=reddit.com', title: 'reddit.com - Google Search');
    expect(res['blocked'], isFalse);

    res = await checkUrl('http://google.com@reddit.com/r/rust');
    expect(res['blocked'], isTrue);
    expect(res['entityId'], equals('rd_rule'));

    res = await checkUrl('http://reddit.com@google.com/search');
    expect(res['blocked'], isFalse);

    // Regra com caminho youtube.com/shorts
    res = await checkUrl('https://www.youtube.com/shorts/abc');
    expect(res['blocked'], isTrue);
    expect(res['entityId'], equals('yt_shorts'));

    res = await checkUrl('https://www.youtube.com/watch?v=123');
    expect(res['blocked'], isFalse);

    res = await checkUrl('https://www.youtube.com/watch?v=123&next=/shorts');
    expect(res['blocked'], isFalse);

    // Palavra-chave reels
    res = await checkUrl('https://www.instagram.com/reels/123');
    expect(res['blocked'], isTrue);
    expect(res['entityId'], equals('kw_reels'));

    res = await checkUrl('https://news.ycombinator.com/', title: 'Melhores Reels da semana');
    expect(res['blocked'], isTrue);
    expect(res['entityId'], equals('kw_reels'));

    // App permitido / grupo "Code"
    res = await checkUrl('https://www.reddit.com/r/code', title: 'Code');
    expect(res['whitelisted'], isNot(true));
    expect(res['blocked'], isTrue);
    expect(res['entityId'], equals('rd_rule'));

    res = await checkUrl('https://leetcode.com/problems', title: 'Code');
    expect(res['blocked'], isFalse);

    // IDN / punycode
    res = await checkUrl('https://xn--mnchen-3ya.de/rathaus');
    expect(res['blocked'], isTrue);
    expect(res['entityId'], equals('idn_rule'));

    res = await checkUrl('https://bücher.example/katalog');
    expect(res['blocked'], isTrue);
    expect(res['entityId'], equals('puny_rule'));
  });

  test('MATCH-1 Extensões Chrome e Firefox aplicam a mesma regra estrita em JS', () async {
    final whichNode = await Process.run('which', ['node']);
    if (whichNode.exitCode != 0) {
      fail('node not found');
    }

    const script = r'''
const assert = require('assert');
const fs = require('fs');
const vm = require('vm');

function loadBackground(bgPath, sitesPayload) {
  const noop = () => {};
  const sandbox = {
    console,
    URL,
    URLSearchParams,
    TextDecoder,
    AbortController,
    setTimeout: () => 0,
    clearTimeout: noop,
    setInterval: () => 0,
    clearInterval: noop,
    importScripts: noop,
    navigator: { userAgent: 'Mozilla/5.0', userAgentData: { brands: [] } },
    ChronosFocusCore: {
      normalizeFilters: (f) => f || {},
      buildFocusCss: () => '',
      DEFAULT_FOCUS_FILTERS: {},
    },
    fetch: (url) => {
      if (String(url).includes('/api/status')) {
        return Promise.resolve({
          ok: true,
          status: 200,
          json: async () => ({ sites: sitesPayload, port: 4545 }),
        });
      }
      return Promise.resolve({ ok: false, status: 500, json: async () => ({}) });
    },
    chrome: {
      runtime: {
        id: 'test-ext',
        lastError: null,
        getManifest: () => ({ version: '1.2.0' }),
        getURL: (p) => 'chrome-extension://test-ext/' + p,
        onMessage: { addListener: noop },
        onInstalled: { addListener: noop },
        onStartup: { addListener: noop },
        sendMessage: () => Promise.resolve(),
      },
      storage: {
        local: { get: (_k, cb) => cb && cb({}), set: (_o, cb) => cb && cb(), remove: noop },
        session: { get: (_k, cb) => cb && cb({}), set: noop, remove: noop },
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
    },
  };
  sandbox.globalThis = sandbox;
  sandbox.self = sandbox;
  vm.runInNewContext(fs.readFileSync(bgPath, 'utf8'), sandbox);
  return sandbox;
}

const sites = [
  { entityId: 'x_rule', displayName: 'X', targetType: 'SITE', pattern: 'x.com', isBlocked: true, remainingSeconds: 0 },
  { entityId: 'ex_rule', displayName: 'Example', targetType: 'SITE', pattern: 'example.org', isBlocked: true, remainingSeconds: 0 },
  { entityId: 'rd_rule', displayName: 'Reddit', targetType: 'SITE', pattern: 'reddit.com', isBlocked: true, remainingSeconds: 0 },
  { entityId: 'yt_shorts', displayName: 'YT Shorts', targetType: 'SITE', pattern: 'youtube.com/shorts', isBlocked: true, remainingSeconds: 0 },
  { entityId: 'kw_reels', displayName: 'Reels', targetType: 'KEYWORD', pattern: 'reels', isBlocked: true, remainingSeconds: 0 },
  { entityId: 'idn_rule', displayName: 'Munchen', targetType: 'SITE', pattern: 'münchen.de', isBlocked: true, remainingSeconds: 0 },
  { entityId: 'puny_rule', displayName: 'Bucher', targetType: 'SITE', pattern: 'xn--bcher-kva.example', isBlocked: true, remainingSeconds: 0 },
  { entityId: 'code_grp', displayName: 'Code', targetType: 'GROUP', pattern: JSON.stringify({ apps: [{ name: 'Code', exec: 'code' }], sites: [] }), isBlocked: true, remainingSeconds: 0 },
  { entityId: 'fx_app', displayName: 'Firefox', targetType: 'APP', pattern: 'firefox', isBlocked: true, remainingSeconds: 0 },
  { entityId: 'gh_rule', displayName: 'GitHub', targetType: 'SITE', pattern: 'HTTPS://WWW.GITHUB.COM.', isBlocked: true, remainingSeconds: 0 },
];

(async () => {
for (const bgPath of ['./chronos_extension/background.js', './chronos_extension_firefox/background.js']) {
  const ctx = loadBackground(bgPath, sites);
  await ctx.syncWithChronos();

  // x.com
  assert.strictEqual(ctx.matchAnyRule('https://netflix.com/browse', ''), null, bgPath + ' netflix vs x.com');
  assert.strictEqual(ctx.matchAnyRule('https://dropbox.com/home', ''), null, bgPath + ' dropbox vs x.com');
  assert.strictEqual(ctx.matchAnyRule('https://box.com/files', ''), null, bgPath + ' box vs x.com');
  assert.strictEqual(ctx.matchAnyRule('https://x.com/home', '')?.entityId, 'x_rule', bgPath + ' x.com');
  assert.strictEqual(ctx.matchAnyRule('https://M.X.COM:443/home', '')?.entityId, 'x_rule', bgPath + ' m.x.com');

  // example.org
  assert.strictEqual(ctx.matchAnyRule('https://myexample.org/', ''), null, bgPath + ' myexample.org');

  // reddit.com
  assert.strictEqual(ctx.matchAnyRule('https://news.ycombinator.com/', 'Notícia sobre reddit.com'), null, bgPath + ' reddit in title');
  assert.strictEqual(ctx.matchAnyRule('https://www.google.com/search?q=reddit.com', 'reddit.com - Google'), null, bgPath + ' reddit in query');
  assert.strictEqual(ctx.matchAnyRule('http://google.com@reddit.com/r/rust', '')?.entityId, 'rd_rule', bgPath + ' userinfo@reddit.com');
  assert.strictEqual(ctx.matchAnyRule('http://reddit.com@google.com/search', ''), null, bgPath + ' reddit@google.com');

  // youtube.com/shorts
  assert.strictEqual(ctx.matchAnyRule('https://www.youtube.com/shorts/abc', '')?.entityId, 'yt_shorts', bgPath + ' /shorts/abc');
  assert.strictEqual(ctx.matchAnyRule('https://www.youtube.com/watch?v=123', ''), null, bgPath + ' /watch');
  assert.strictEqual(ctx.matchAnyRule('https://www.youtube.com/watch?v=123&next=/shorts', ''), null, bgPath + ' /watch?next=/shorts');

  // github.com (subdomains, upper, trailing dot, port, fake suffix, query)
  assert.strictEqual(ctx.matchAnyRule('https://gist.github.com/user', '')?.entityId, 'gh_rule', bgPath + ' gist.github.com');
  assert.strictEqual(ctx.matchAnyRule('HTTPS://GITHUB.COM.:8443/a', '')?.entityId, 'gh_rule', bgPath + ' upper+dot+port');
  assert.strictEqual(ctx.matchAnyRule('https://github.com.evil.io/', ''), null, bgPath + ' github.com.evil.io');
  assert.strictEqual(ctx.matchAnyRule('https://news.ycombinator.com/?r=github.com', 'github.com'), null, bgPath + ' github.com in query/title');

  // keyword reels
  assert.strictEqual(ctx.matchAnyRule('https://www.instagram.com/reels/123', '')?.entityId, 'kw_reels', bgPath + ' reels url');
  assert.strictEqual(ctx.matchAnyRule('https://news.ycombinator.com/', 'Melhores Reels') ?.entityId, 'kw_reels', bgPath + ' reels title');

  // App "Code" and "Firefox" must NOT match URLs (and Firefox must NOT trigger x.com!)
  assert.strictEqual(ctx.matchAnyRule('https://leetcode.com/problems', 'Code'), null, bgPath + ' Code app');
  assert.strictEqual(ctx.matchAnyRule('https://www.reddit.com/r/code', '')?.entityId, 'rd_rule', bgPath + ' reddit/r/code');

  // IDN / punycode
  assert.strictEqual(ctx.matchAnyRule('https://xn--mnchen-3ya.de/info', '')?.entityId, 'idn_rule', bgPath + ' punycode url vs idn rule');
  assert.strictEqual(ctx.matchAnyRule('https://bücher.example/kat', '')?.entityId, 'puny_rule', bgPath + ' idn url vs punycode rule');
}
console.log('MATCH1_JS_OK');
})().catch((e) => { console.error(e); process.exit(1); });
''';

    final res = await Process.run('node', ['-e', script]);
    expect(res.exitCode, equals(0), reason: 'stderr: ${res.stderr}\nstdout: ${res.stdout}');
    expect(res.stdout.toString(), contains('MATCH1_JS_OK'));
  });
}
