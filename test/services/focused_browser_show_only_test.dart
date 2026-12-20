import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/focused_browser_policy.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:flutter_test/flutter_test.dart';

FocusFiltersDto _filters({
  bool ytShowOnlyEnabled = false,
  List<String> ytShowOnlyTypes = const [],
  bool ytBlockShorts = false,
}) {
  return FocusFiltersDto(
    blockShorts: false,
    grayscaleMode: false,
    educationalOnly: false,
    blockFeed: false,
    blockComments: false,
    blockNotifications: false,
    ytBlockShorts: ytBlockShorts,
    ytBlockPlayables: false,
    ytEducationalMode: false,
    ytBlockSidebar: false,
    ytBlockComments: false,
    ytShowOnlyEnabled: ytShowOnlyEnabled,
    ytShowOnlyTypes: ytShowOnlyTypes,
    igBlockReels: false,
    igBlockFeed: false,
    igBlockComments: false,
    ttBlockFeed: false,
    rdBlockFeed: false,
    rdBlockComments: false,
    rdBlockNsfw: false,
    twBlockFeed: false,
    twBlockTrends: false,
    twBlockSensitive: false,
    liBlockFeed: false,
    globalGrayscale: false,
    globalBlockNotifications: false,
    hudAlpha: 0.94,
    hudHideToEye: true,
    hudScale: 1.0,
    launcherFilterEnabled: false,
    launcherBlockedTags: const [],
    launcherBlockedNames: const [],
  );
}

Future<Map<String, dynamic>> _runGeneratedJsInNode({
  required String generatedJs,
  required String scenario,
}) async {
  final harness = r'''
const generatedJs = process.argv[1];
const scenario = process.argv[2];

function makeEl(tagName, attrsInit = {}, children = []) {
  const attrs = Object.assign({}, attrsInit);
  const el = {
    tagName: String(tagName).toUpperCase(),
    localName: String(tagName).toLowerCase(),
    children: [],
    parentNode: null,
    classList: {
      add: (c) => {
        const cur = new Set(String(attrs.class || '').split(/\s+/).filter(Boolean));
        cur.add(c);
        attrs.class = Array.from(cur).join(' ');
      },
      remove: (c) => {
        const cur = new Set(String(attrs.class || '').split(/\s+/).filter(Boolean));
        cur.delete(c);
        attrs.class = Array.from(cur).join(' ');
      },
    },
    getAttribute: (name) => (Object.prototype.hasOwnProperty.call(attrs, name) ? attrs[name] : null),
    setAttribute: (name, val) => { attrs[name] = String(val); },
    removeAttribute: (name) => { delete attrs[name]; },
    hasAttribute: (name) => Object.prototype.hasOwnProperty.call(attrs, name),
    appendChild: (child) => {
      child.parentNode = el;
      el.children.push(child);
      return child;
    },
    querySelectorAll: (sel) => queryAllUnder(el, sel),
    querySelector: (sel) => queryAllUnder(el, sel)[0] || null,
  };
  for (const ch of children) el.appendChild(ch);
  return el;
}

function makeVideoCard(tagName, videoId, isShort = false) {
  const href = isShort ? '/shorts/' + videoId : '/watch?v=' + videoId;
  const link = makeEl('a', { href });
  const card = makeEl(tagName, { 'data-vid': videoId }, [link]);
  card.videoId = videoId;
  return card;
}

function splitTopLevelCommas(str) {
  const parts = [];
  let depth = 0;
  let quote = '';
  let cur = '';
  for (let i = 0; i < str.length; i++) {
    const ch = str[i];
    if (quote) {
      cur += ch;
      if (ch === quote && str[i - 1] !== '\\') quote = '';
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      cur += ch;
      continue;
    }
    if (ch === '(' || ch === '[') depth++;
    else if (ch === ')' || ch === ']') depth = Math.max(0, depth - 1);
    if (ch === ',' && depth === 0) {
      if (cur.trim()) parts.push(cur.trim());
      cur = '';
    } else {
      cur += ch;
    }
  }
  if (cur.trim()) parts.push(cur.trim());
  return parts;
}

function splitTopLevelSpaces(str) {
  const parts = [];
  let depth = 0;
  let quote = '';
  let cur = '';
  for (let i = 0; i < str.length; i++) {
    const ch = str[i];
    if (quote) {
      cur += ch;
      if (ch === quote && str[i - 1] !== '\\') quote = '';
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      cur += ch;
      continue;
    }
    if (ch === '(' || ch === '[') depth++;
    else if (ch === ')' || ch === ']') depth = Math.max(0, depth - 1);
    if (/\s/.test(ch) && depth === 0) {
      if (cur.trim()) parts.push(cur.trim());
      cur = '';
    } else {
      cur += ch;
    }
  }
  if (cur.trim()) parts.push(cur.trim());
  return parts;
}

function matchesCompound(el, compound) {
  let rest = compound.trim();
  if (!rest) return false;
  // Extract :not(...)
  const nots = [];
  rest = rest.replace(/:not\(([^()]+)\)/g, (_, inner) => {
    nots.push(inner.trim());
    return '';
  });
  // Extract [attr op "val"] or [attr]
  const attrChecks = [];
  rest = rest.replace(/\[([^\]=*^$]+)(?:([*^$]?=)(?:"([^"]*)"|'([^']*)'|([^\]]*)))?\]/g, (_, name, op, q1, q2, q3) => {
    const val = q1 !== undefined ? q1 : q2 !== undefined ? q2 : q3;
    attrChecks.push({ name: name.trim(), op: op || '', val });
    return '';
  });
  // Extract .class and #id and tag
  const classChecks = [];
  rest = rest.replace(/\.([A-Za-z0-9_-]+)/g, (_, cls) => {
    classChecks.push(cls);
    return '';
  });
  let idCheck = null;
  rest = rest.replace(/#([A-Za-z0-9_-]+)/g, (_, id) => {
    idCheck = id;
    return '';
  });
  const tag = rest.trim().toLowerCase();
  if (tag && tag !== '*' && el.localName !== tag) return false;
  if (idCheck && el.getAttribute('id') !== idCheck) return false;
  for (const cls of classChecks) {
    const classes = String(el.getAttribute('class') || '').split(/\s+/);
    if (!classes.includes(cls)) return false;
  }
  for (const ac of attrChecks) {
    if (!el.hasAttribute(ac.name)) return false;
    if (ac.val !== undefined) {
      const actual = String(el.getAttribute(ac.name) || '');
      if (ac.op === '=' && actual !== ac.val) return false;
      if (ac.op === '*=' && !actual.includes(ac.val)) return false;
      if (ac.op === '^=' && !actual.startsWith(ac.val)) return false;
      if (ac.op === '$=' && !actual.endsWith(ac.val)) return false;
    }
  }
  for (const n of nots) {
    if (matchesCompound(el, n)) return false;
  }
  return true;
}

function matchesComplexSelector(el, selector) {
  const parts = splitTopLevelSpaces(selector);
  if (!parts.length) return false;
  if (!matchesCompound(el, parts[parts.length - 1])) return false;
  let cur = el.parentNode;
  for (let i = parts.length - 2; i >= 0; i--) {
    const token = parts[i];
    if (token === '>') {
      // direct child combinator
      i--;
      if (i < 0 || !cur || !matchesCompound(cur, parts[i])) return false;
      cur = cur.parentNode;
      continue;
    }
    while (cur && !matchesCompound(cur, token)) {
      cur = cur.parentNode;
    }
    if (!cur) return false;
    cur = cur.parentNode;
  }
  return true;
}

function matchesSelectorList(el, selectorList) {
  for (const sel of splitTopLevelCommas(selectorList)) {
    if (matchesComplexSelector(el, sel)) return true;
  }
  return false;
}

function queryAllUnder(root, selectorList) {
  const out = [];
  function walk(node) {
    for (const child of node.children || []) {
      if (matchesSelectorList(child, selectorList)) out.push(child);
      walk(child);
    }
  }
  walk(root);
  return out;
}

function isHiddenByCss(el, cssText) {
  const blocks = String(cssText || '').split('}');
  for (const block of blocks) {
    const idx = block.indexOf('{');
    if (idx === -1) continue;
    const sels = block.slice(0, idx).trim();
    const body = block.slice(idx + 1);
    if (!/display\s*:\s*none/i.test(body)) continue;
    if (matchesSelectorList(el, sels)) return true;
  }
  return false;
}

let browseEl;
let trackedCards = [];
let sectionEl = null;
let shortsCardEl = null;
let initialHost = 'm.youtube.com';
let initialPath = '/';

if (scenario === 'desktop_home_regression') {
  initialHost = 'www.youtube.com';
  initialPath = '/';
  const mus = makeVideoCard('ytd-rich-item-renderer', 'MusVid12345');
  const gam = makeVideoCard('ytd-rich-item-renderer', 'GamVid12345');
  sectionEl = makeEl('ytd-rich-section-renderer', { id: 'sec-desktop' });
  browseEl = makeEl('ytd-browse', { 'page-subtype': 'home' }, [mus, gam, sectionEl]);
  trackedCards = [mus, gam];
} else if (scenario === 'mobile_with_subtype_regression') {
  initialHost = 'm.youtube.com';
  initialPath = '/';
  const mus = makeVideoCard('ytm-rich-item-renderer', 'MusVid12345');
  const gam = makeVideoCard('ytm-rich-item-renderer', 'GamVid12345');
  browseEl = makeEl('ytm-browse', { 'page-subtype': 'home' }, [mus, gam]);
  trackedCards = [mus, gam];
} else if (scenario === 'mobile_search_unfiltered' || scenario === 'mobile_channel_unfiltered') {
  initialHost = 'm.youtube.com';
  initialPath = scenario === 'mobile_search_unfiltered' ? '/results' : '/@creator';
  const vid = makeVideoCard(
    scenario === 'mobile_search_unfiltered' ? 'ytm-video-with-context-renderer' : 'ytm-rich-item-renderer',
    'GamVid12345'
  );
  browseEl = makeEl(
    scenario === 'mobile_search_unfiltered' ? 'ytm-search' : 'ytm-browse',
    {},
    [vid]
  );
  trackedCards = [vid];
} else if (scenario === 'known_false_retry') {
  const unk = makeVideoCard('ytm-rich-item-renderer', 'UnkVid12345');
  browseEl = makeEl('ytm-browse', {}, [unk]);
  trackedCards = [unk];
} else {
  // Real mobile DOM: ytm-browse WITHOUT page-subtype!
  const mus = makeVideoCard('ytm-rich-item-renderer', 'MusVid12345');
  const gam = makeVideoCard('ytm-rich-item-renderer', 'GamVid12345');
  const ctxMus = makeVideoCard('ytm-video-with-context-renderer', 'MusVid22222');
  sectionEl = makeEl('ytm-rich-section-renderer', { id: 'sec-mobile' });
  shortsCardEl = makeVideoCard('ytm-shorts-lockup-view-model', 'ShrMus12345', true);
  browseEl = makeEl('ytm-browse', {}, [mus, gam, ctxMus, sectionEl, shortsCardEl]);
  trackedCards = [mus, gam, ctxMus, shortsCardEl];
}

const styleEl = makeEl('style', { id: 'chronos-focus-css' });
styleEl.textContent = '';
const headEl = makeEl('head', {}, [styleEl]);
const docEl = makeEl('html', {}, [headEl, makeEl('body', {}, [browseEl])]);

const document = {
  documentElement: docEl,
  head: headEl,
  getElementById: (id) => (id === 'chronos-focus-css' ? styleEl : null),
  createElement: (tag) => {
    const el = makeEl(tag);
    el.textContent = '';
    return el;
  },
  querySelectorAll: (sel) => queryAllUnder(docEl, sel),
  querySelector: (sel) => queryAllUnder(docEl, sel)[0] || null,
};

const listeners = {};
const locationObj = {
  hostname: initialHost,
  pathname: initialPath,
  origin: 'https://' + initialHost,
  href: 'https://' + initialHost + initialPath + (scenario === 'mobile_search_unfiltered' ? '?search_query=roblox' : ''),
  replace: () => {},
};
const window = {
  location: locationObj,
  history: {
    pushState: (_s, _t, url) => {
      if (url) {
        const u = new URL(url, locationObj.origin);
        locationObj.pathname = u.pathname;
        locationObj.href = u.href;
      }
    },
    replaceState: (_s, _t, url) => {
      if (url) {
        const u = new URL(url, locationObj.origin);
        locationObj.pathname = u.pathname;
        locationObj.href = u.href;
      }
    },
  },
  addEventListener: (ev, fn) => {
    listeners[ev] = listeners[ev] || [];
    listeners[ev].push(fn);
  },
};
globalThis.window = window;
globalThis.document = document;
globalThis.MutationObserver = undefined;

let fetchCalls = 0;
globalThis.fetch = async () => {
  fetchCalls += 1;
  throw new Error('fetch must not be called');
};

const channelMessages = [];
let channelCallCount = 0;
let queuedStalePayload = null;

if (scenario !== 'channel_missing') {
  window.ChronosYoutubeClassify = {
    postMessage: (raw) => {
      channelCallCount += 1;
      if (scenario === 'channel_throws') {
        throw new Error('channel postMessage failed');
      }
      const msg = JSON.parse(raw);
      channelMessages.push(msg);
      if (scenario === 'channel_error_response') {
        setTimeout(() => {
          window.__chronosOnYoutubeClassifyResult({
            requestId: msg.requestId,
            pageGen: msg.pageGen,
            pageUrl: msg.pageUrl,
            success: false,
            results: [],
          });
        }, 5);
        return;
      }
      if (scenario === 'stale_after_navigation') {
        if (channelCallCount === 1) {
          // Hold page 1 response until after navigation!
          queuedStalePayload = {
            requestId: msg.requestId,
            pageGen: msg.pageGen,
            pageUrl: msg.pageUrl,
            success: true,
            results: (msg.items || []).map((it) => ({
              id: it.id,
              types: ['musica'],
              known: true,
            })),
          };
          return;
        }
        // Page 2 returns jogos (disallowed) for MusVid12345 so any reveal must come from stale page 1!
        setTimeout(() => {
          window.__chronosOnYoutubeClassifyResult({
            requestId: msg.requestId,
            pageGen: msg.pageGen,
            pageUrl: msg.pageUrl,
            success: true,
            results: (msg.items || []).map((it) => ({
              id: it.id,
              types: ['jogos'],
              known: true,
            })),
          });
        }, 5);
        return;
      }
      if (scenario === 'known_false_retry') {
        const attempt = channelCallCount;
        setTimeout(() => {
          window.__chronosOnYoutubeClassifyResult({
            requestId: msg.requestId,
            pageGen: msg.pageGen,
            pageUrl: msg.pageUrl,
            success: true,
            results: [
              attempt === 1
                ? { id: 'UnkVid12345', types: [], known: false }
                : { id: 'UnkVid12345', types: ['musica'], known: true },
            ],
          });
        }, 5);
        return;
      }
      if (scenario === 'delayed_until_manual') {
        return;
      }
      setTimeout(() => {
        const map = {
          MusVid12345: ['musica'],
          GamVid12345: ['jogos'],
          MusVid22222: ['musica'],
          ShrMus12345: ['musica'],
        };
        window.__chronosOnYoutubeClassifyResult({
          requestId: msg.requestId,
          pageGen: msg.pageGen,
          pageUrl: msg.pageUrl,
          success: true,
          results: (msg.items || []).map((it) => ({
            id: it.id,
            types: map[it.id] || [],
            known: Object.prototype.hasOwnProperty.call(map, it.id),
          })),
        });
      }, 5);
    },
  };
}

let fakeNowOffset = 0;
const origDateNow = Date.now;
Date.now = () => origDateNow() + fakeNowOffset;
const origSetTimeout = globalThis.setTimeout;
globalThis.setTimeout = (fn, ms) => {
  if (scenario === 'known_false_retry' && ms >= 2000) {
    return origSetTimeout(() => {
      fakeNowOffset += ms + 50;
      fn();
    }, 25);
  }
  return origSetTimeout(fn, ms);
};

let createFilterCalls = 0;
const core = require('./chronos_extension/focus_filters_core.js');
const origCreate = core.createYoutubeTypeFilter;
core.createYoutubeTypeFilter = function () {
  createFilterCalls += 1;
  return origCreate.apply(this, arguments);
};
window.ChronosFocusCore = core;

eval(generatedJs);

function snapshotCards() {
  return trackedCards.map((c) => ({
    videoId: c.videoId,
    ok: c.getAttribute('data-chronos-yt-ok'),
    hiddenByCss: isHiddenByCss(c, styleEl.textContent),
  }));
}

async function finish() {
  const immediateCards = snapshotCards();
  const sectionHiddenImmediate = sectionEl ? isHiddenByCss(sectionEl, styleEl.textContent) : null;

  await new Promise((r) => origSetTimeout(r, 25));
  const afterFirst = snapshotCards();
  const countAfterFirst = channelCallCount;

  if (scenario === 'known_false_retry') {
    await new Promise((r) => origSetTimeout(r, 120));
  }

  if (scenario === 'stale_after_navigation') {
    // Navigate to subscriptions page (new SPA page) with MusVid12345 card on it
    window.history.pushState({}, '', '/feed/subscriptions');
    for (const fn of listeners['yt-navigate-finish'] || []) fn();
    await new Promise((r) => origSetTimeout(r, 25));
    // Now deliver stale response from page 1 (which said musica)!
    if (queuedStalePayload && typeof window.__chronosOnYoutubeClassifyResult === 'function') {
      window.__chronosOnYoutubeClassifyResult(queuedStalePayload);
    }
    await new Promise((r) => origSetTimeout(r, 25));
  }

  const afterRetry = snapshotCards();
  const sectionHiddenFinal = sectionEl ? isHiddenByCss(sectionEl, styleEl.textContent) : null;

  console.log(JSON.stringify({
    createFilterCalls,
    fetchCalls,
    channelCallCount,
    countAfterFirst,
    channelMessages,
    immediateCards,
    afterFirst,
    afterRetry,
    sectionHiddenImmediate,
    sectionHiddenFinal,
    css: styleEl.textContent,
  }));
  process.exit(0);
}

finish();
''';

  final res = await Process.run('node', ['-e', harness, generatedJs, scenario]);
  expect(res.exitCode, 0, reason: 'Node failed: ${res.stderr}');
  return jsonDecode(res.stdout.toString().trim()) as Map<String, dynamic>;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late String chromeCoreJs;
  late String firefoxCoreJs;

  setUpAll(() {
    chromeCoreJs = File('chronos_extension/focus_filters_core.js').readAsStringSync();
    firefoxCoreJs = File('chronos_extension_firefox/focus_filters_core.js').readAsStringSync();
  });

  test('FB-1 r2: focus_filters_core.js das duas extensões são idênticos', () {
    expect(firefoxCoreJs, chromeCoreJs);
  });

  test('FB-1 r2: DOM móvel real (ytm-browse SEM page-subtype) esconde cartões até classificar e usa JavaScriptChannel sem fetch', () async {
    final filtersMap = FocusedBrowserPolicy.filtersToJsMap(
      _filters(ytShowOnlyEnabled: true, ytShowOnlyTypes: ['musica']),
    );
    final bootstrapOnly = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: '',
      filtersMap: filtersMap,
    );
    expect(bootstrapOnly, isNot(contains('127.0.0.1')));
    expect(bootstrapOnly, isNot(contains('fetch(')));

    final js = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: chromeCoreJs,
      filtersMap: filtersMap,
    );

    expect(js, isNot(contains('/api/youtube/classify')));
    expect(js, isNot(contains('fetch(')));
    expect(js, contains('ChronosYoutubeClassify'));
    expect(js, contains('__chronosOnYoutubeClassifyResult'));

    final out = await _runGeneratedJsInNode(
      generatedJs: js,
      scenario: 'delayed_until_manual',
    );
    expect(out['fetchCalls'], 0);
    expect(out['channelCallCount'], greaterThanOrEqualTo(1), reason: 'out=$out');
    expect(out['sectionHiddenImmediate'], isTrue, reason: 'ytm-rich-section-renderer deve ficar escondido na home móvel');

    final immediate = (out['immediateCards'] as List).cast<Map<String, dynamic>>();
    for (final c in immediate) {
      expect(c['ok'], isNull, reason: 'Cartão ${c['videoId']} deve começar sem data-chronos-yt-ok');
      expect(c['hiddenByCss'], isTrue, reason: 'Cartão ${c['videoId']} em ytm-browse sem page-subtype deve ficar escondido antes de classificar: $c');
    }
  });

  test('FB-1 r2: canal devolve known:true musica -> apenas cartões de música aparecem no DOM móvel real', () async {
    final js = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: chromeCoreJs,
      filtersMap: FocusedBrowserPolicy.filtersToJsMap(
        _filters(ytShowOnlyEnabled: true, ytShowOnlyTypes: ['musica']),
      ),
    );

    final out = await _runGeneratedJsInNode(generatedJs: js, scenario: 'allow_music');
    expect(out['fetchCalls'], 0);
    expect(out['sectionHiddenFinal'], isTrue);

    final after = (out['afterFirst'] as List).cast<Map<String, dynamic>>();
    final mus = after.firstWhere((c) => c['videoId'] == 'MusVid12345');
    final musCtx = after.firstWhere((c) => c['videoId'] == 'MusVid22222');
    final shrMus = after.firstWhere((c) => c['videoId'] == 'ShrMus12345');
    final gam = after.firstWhere((c) => c['videoId'] == 'GamVid12345');

    expect(mus['ok'], '1');
    expect(mus['hiddenByCss'], isFalse);
    expect(musCtx['ok'], '1');
    expect(musCtx['hiddenByCss'], isFalse);
    expect(shrMus['ok'], '1');
    expect(shrMus['hiddenByCss'], isFalse);
    expect(gam['ok'], isNull);
    expect(gam['hiddenByCss'], isTrue);
  });

  test('FB-1 r2: resposta known:false mantém cartão escondido e tenta de novo via canal', () async {
    final js = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: chromeCoreJs,
      filtersMap: FocusedBrowserPolicy.filtersToJsMap(
        _filters(ytShowOnlyEnabled: true, ytShowOnlyTypes: ['musica']),
      ),
    );

    final out = await _runGeneratedJsInNode(generatedJs: js, scenario: 'known_false_retry');
    expect(out['countAfterFirst'], 1);
    final afterFirst = (out['afterFirst'] as List).cast<Map<String, dynamic>>();
    expect(afterFirst.first['ok'], isNull);
    expect(afterFirst.first['hiddenByCss'], isTrue);

    expect(out['channelCallCount'], greaterThanOrEqualTo(2));
    final afterRetry = (out['afterRetry'] as List).cast<Map<String, dynamic>>();
    expect(afterRetry.first['ok'], '1');
    expect(afterRetry.first['hiddenByCss'], isFalse);
  });

  test('FB-1 r2: canal com erro ou ausente mantém todos os cartões escondidos', () async {
    final js = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: chromeCoreJs,
      filtersMap: FocusedBrowserPolicy.filtersToJsMap(
        _filters(ytShowOnlyEnabled: true, ytShowOnlyTypes: ['musica']),
      ),
    );

    for (final scenario in ['channel_missing', 'channel_throws', 'channel_error_response']) {
      final out = await _runGeneratedJsInNode(generatedJs: js, scenario: scenario);
      final after = (out['afterFirst'] as List).cast<Map<String, dynamic>>();
      for (final c in after) {
        expect(c['ok'], isNull, reason: 'Cenário $scenario não pode liberar cartão ${c['videoId']}');
        expect(c['hiddenByCss'], isTrue, reason: 'Cenário $scenario deve manter ${c['videoId']} escondido');
      }
    }
  });

  test('FB-1 r2 regressão: desktop e extensão com page-subtype continuam iguais, busca/canal ficam visíveis e desligado não injeta canal', () async {
    final js = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: chromeCoreJs,
      filtersMap: FocusedBrowserPolicy.filtersToJsMap(
        _filters(ytShowOnlyEnabled: true, ytShowOnlyTypes: ['musica']),
      ),
    );

    for (final scenario in ['desktop_home_regression', 'mobile_with_subtype_regression']) {
      final out = await _runGeneratedJsInNode(generatedJs: js, scenario: scenario);
      final after = (out['afterFirst'] as List).cast<Map<String, dynamic>>();
      final mus = after.firstWhere((c) => c['videoId'] == 'MusVid12345');
      final gam = after.firstWhere((c) => c['videoId'] == 'GamVid12345');
      expect(mus['ok'], '1', reason: '$scenario deve liberar música');
      expect(mus['hiddenByCss'], isFalse);
      expect(gam['ok'], isNull, reason: '$scenario deve manter jogos escondido');
      expect(gam['hiddenByCss'], isTrue);
    }

    for (final scenario in ['mobile_search_unfiltered', 'mobile_channel_unfiltered']) {
      final out = await _runGeneratedJsInNode(generatedJs: js, scenario: scenario);
      final after = (out['afterFirst'] as List).cast<Map<String, dynamic>>();
      expect(after.first['hiddenByCss'], isFalse, reason: '$scenario não deve esconder resultados de busca/canal');
    }

    final jsDisabled = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: chromeCoreJs,
      filtersMap: FocusedBrowserPolicy.filtersToJsMap(
        _filters(ytShowOnlyEnabled: false, ytShowOnlyTypes: ['musica']),
      ),
    );
    expect(jsDisabled, isNot(contains('__chronosYtTypeFilter')));
    expect(jsDisabled, isNot(contains('ChronosYoutubeClassify')));
    expect(jsDisabled, isNot(contains('__chronosOnYoutubeClassifyResult')));

    final jsEmpty = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: chromeCoreJs,
      filtersMap: FocusedBrowserPolicy.filtersToJsMap(
        _filters(ytShowOnlyEnabled: true, ytShowOnlyTypes: const []),
      ),
    );
    expect(jsEmpty, isNot(contains('__chronosYtTypeFilter')));
    expect(jsEmpty, isNot(contains('ChronosYoutubeClassify')));
  });

  test('FB-1 r2: resultado que chega depois da troca de página é ignorado', () async {
    final js = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
      coreJs: chromeCoreJs,
      filtersMap: FocusedBrowserPolicy.filtersToJsMap(
        _filters(ytShowOnlyEnabled: true, ytShowOnlyTypes: ['musica']),
      ),
    );

    final out = await _runGeneratedJsInNode(
      generatedJs: js,
      scenario: 'stale_after_navigation',
    );
    expect(out['channelCallCount'], greaterThanOrEqualTo(2));
    final finalCards = (out['afterRetry'] as List).cast<Map<String, dynamic>>();
    final mus = finalCards.firstWhere((c) => c['videoId'] == 'MusVid12345');
    expect(
      mus['ok'],
      isNull,
      reason: 'Resposta atrasada da página anterior (musica) não pode liberar cartão da página nova (jogos)',
    );
    expect(mus['hiddenByCss'], isTrue);
  });
}
