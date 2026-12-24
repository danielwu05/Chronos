// Caça a bugs 23/12 (frente H): respiro, lista branca, regras sobrepostas, voltar (bfcache) e app fora do ar.
const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const json = (body) => ({ ok: true, status: 200, json: async () => body });
const extDirOf = (kind) =>
  path.resolve(__dirname, kind === "firefox" ? "../../chronos_extension_firefox" : "../../chronos_extension");
const originOf = (kind) => `${kind === "firefox" ? "moz" : "chrome"}-extension://chronos-test-id`;
const run = (context, file) => vm.runInContext(fs.readFileSync(file, "utf8"), context, { filename: file });

function safeTimeout(fn, ms, ...args) {
  const t = setTimeout(fn, ms, ...args);
  if (t && typeof t.unref === "function") t.unref();
  return t;
}

/** Background com storage e rede falsos; `fetchImpl(url, init)` responde pela API. */
async function loadBackground(kind, { fetchImpl, storage = {}, clock = null } = {}) {
  const tabs = new Map();
  const writes = [];
  const badges = [];
  const updates = [];
  const listeners = { nav: [], message: [] };
  const on = (list) => ({ addListener: (fn) => list && list.push(fn) });
  const runtime = {
    lastError: null,
    getManifest: () => ({ version: "1.1.0" }),
    getURL: (p) => `${originOf(kind)}/${p}`,
    sendMessage: () => Promise.resolve(null),
    onMessage: on(listeners.message),
    onUpdateAvailable: on(),
  };
  const area = {
    get: (keys, cb) => {
      const out = {};
      for (const k of [].concat(keys)) if (k in storage) out[k] = storage[k];
      if (cb) cb(out);
      return Promise.resolve(out);
    },
    set: (items, cb) => {
      writes.push(Object.keys(items));
      Object.assign(storage, JSON.parse(JSON.stringify(items)));
      if (cb) cb();
      return Promise.resolve();
    },
    remove: () => Promise.resolve(),
  };
  const chrome = {
    runtime,
    storage: { local: area, session: area },
    tabs: {
      query: (_q, cb) => cb(Array.from(tabs.values())),
      get: (id, cb) => cb(tabs.get(id)),
      update: (id, props) => {
        updates.push({ tabId: id, url: props.url });
        tabs.set(id, { ...(tabs.get(id) || { id, active: true, title: "" }), url: props.url });
        return Promise.resolve();
      },
      sendMessage: () => Promise.resolve(),
      onUpdated: on(),
      onActivated: on(),
      onRemoved: on(),
    },
    windows: { getLastFocused: (_o, cb) => cb({ id: 1, focused: true }), onRemoved: on() },
    webNavigation: { onBeforeNavigate: on(listeners.nav), onHistoryStateUpdated: on() },
    alarms: { create() {}, clear() {}, onAlarm: on() },
    action: { setBadgeText: (b) => badges.push(b.text), setBadgeBackgroundColor() {} },
    browserAction: { setBadgeText: (b) => badges.push(b.text), setBadgeBackgroundColor() {} },
    extension: { isAllowedIncognitoAccess: (cb) => (cb ? cb(false) : Promise.resolve(false)) },
  };
  const context = {
    console, URL, URLSearchParams, AbortController, TextDecoder,
    setTimeout: safeTimeout,
    clearTimeout,
    ...(clock ? clock.globals : {}),
    setInterval: () => 0,
    clearInterval() {},
    chrome,
    fetch: async (url, init) => fetchImpl(String(url), init || {}),
    importScripts: (f) => run(context, path.join(extDirOf(kind), f)),
  };
  if (kind === "firefox") context.browser = { runtime: { ...runtime, getBrowserInfo: async () => ({}) } };
  context.globalThis = context;
  vm.createContext(context);
  if (kind === "firefox") run(context, path.join(extDirOf(kind), "focus_filters_core.js"));
  run(context, path.join(extDirOf(kind), "background.js"));
  await wait(20);
  return {
    context,
    tabs,
    updates,
    storage,
    writes,
    badges,
    navigate: (tabId, url) => {
      tabs.set(tabId, { id: tabId, active: true, title: "", url });
      for (const fn of listeners.nav) fn({ tabId, frameId: 0, url });
    },
    send: (msg, sender = {}) =>
      new Promise((resolve) => {
        for (const fn of listeners.message) fn(msg, sender, resolve);
      }),
  };
}

/** Relógio virtual: Date e setTimeout só andam com `advance`. */
function virtualClock() {
  let now = Date.UTC(2026, 11, 23, 12);
  let seq = 0;
  const timers = new Map();
  const settle = async () => {
    for (let i = 0; i < 5; i += 1) await new Promise((r) => setImmediate(r));
  };
  return {
    now: () => now,
    globals: {
      Date: class extends Date {
        constructor(...a) { super(...(a.length ? a : [now])); }
        static now() { return now; }
      },
      setTimeout: (fn, ms = 0) => {
        timers.set((seq += 1), { at: now + Math.max(0, Number(ms) || 0), fn });
        return seq;
      },
      clearTimeout: (id) => timers.delete(id),
    },
    advance: async (ms) => {
      const end = now + ms;
      await settle();
      for (;;) {
        const next = [...timers].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at || a[0] - b[0])[0];
        if (!next) break;
        timers.delete(next[0]);
        now = Math.max(now, next[1].at);
        next[1].fn();
        await settle();
      }
      now = end;
    },
  };
}

/** API falsa: `sites` do /api/status e `check` do /api/check podem mudar durante o teste. */
function api(state) {
  return async (url, init) => {
    if (url.includes("/api/status")) {
      const body = json({ sites: state.sites || [], antiCheatActive: true, focusFilters: state.filters || {}, adultFilter: state.adultFilter });
      if (state.statusGate) await state.statusGate;
      return body;
    }
    if (url.includes("/api/check")) return json(state.check || { blocked: false, matched: false });
    if (url.includes("/api/breath/complete")) return json(state.complete);
    if (url.includes("/api/launchers/resolve")) {
      if (state.resolveGate) await state.resolveGate;
      return json(state.resolve);
    }
    if (url.includes("/api/events")) return { ok: false, status: 503 };
    return json({ success: true });
  };
}

const rule = (over) => ({
  entityId: "r", displayName: "Regra", targetType: "SITE", pattern: "example.org",
  isBlocked: false, remainingSeconds: 600, breathSeconds: 0, requiresBreath: false, breathGraceUntil: null, ...over,
});

/** Content script + núcleo real, com DOM mínimo. */
function loadContent(kind, { href, respond }) {
  const sent = [];
  const replaced = [];
  const listeners = {};
  const add = (evt, fn) => (listeners[evt] = listeners[evt] || []).push(fn);
  const attrs = () => ({ setAttribute() {}, removeAttribute() {}, appendChild() {}, classList: { add() {}, remove() {} } });
  const u = new URL(href);
  const window = {
    location: { href, origin: u.origin, pathname: u.pathname, hostname: u.hostname, protocol: u.protocol, host: u.host, replace: (x) => replaced.push(x) },
    addEventListener: add,
    dispatchEvent() {},
  };
  window.top = window.self = window;
  const document = {
    documentElement: attrs(), head: attrs(), body: { textContent: "" }, title: "", readyState: "complete", visibilityState: "visible",
    images: [], hasFocus: () => true, getElementById: () => ({ textContent: "" }), createElement: attrs,
    querySelector: () => null, querySelectorAll: () => [], addEventListener: add, dispatchEvent() {},
  };
  const context = {
    console, URL, window, document, setTimeout: safeTimeout, clearTimeout, setInterval: () => 0,
    MutationObserver: class { observe() {} },
    chrome: {
      runtime: {
        lastError: null, getManifest: () => ({ manifest_version: 3 }), getURL: (p) => `${originOf(kind)}/${p}`,
        sendMessage: (msg, cb) => {
          sent.push(msg);
          const r = respond(msg);
          if (cb) cb(r);
        },
        onMessage: { addListener() {} },
      },
      storage: { local: { get: (_k, cb) => cb({}) } },
    },
  };
  context.globalThis = context;
  vm.createContext(context);
  run(context, path.join(extDirOf(kind), "focus_filters_core.js"));
  run(context, path.join(extDirOf(kind), "content.js"));
  return { sent, replaced, fire: (evt, detail) => (listeners[evt] || []).forEach((fn) => fn(detail)) };
}

/** breath.html com cliques e relógio controlados pelo teste. */
function loadBreathPage(kind, { respond, historyLength = 1 }) {
  const els = {};
  for (const id of ["breath-badge", "breath-countdown", "breath-question", "breath-subtitle", "breath-error", "btn-give-up", "btn-open"]) {
    els[id] = { textContent: "", disabled: false, hidden: false, addEventListener: (_e, fn) => (els[id].click = fn) };
  }
  const sent = [];
  const replaced = [];
  const calls = { back: 0, close: 0 };
  let tick = () => {};
  const context = {
    URLSearchParams, setInterval: (fn) => { tick = fn; return 1; }, clearInterval: () => { tick = () => {}; },
    document: { readyState: "complete", getElementById: (id) => els[id], addEventListener() {} },
    window: {
      location: { search: "?entity=r&name=R&secs=2&url=https%3A%2F%2Fexample.org%2F", replace: (x) => replaced.push(x) },
      history: { length: historyLength, back: () => { calls.back += 1; } },
      close: () => { calls.close += 1; },
    },
    chrome: { runtime: { lastError: null, sendMessage: (m, cb) => { sent.push(m.type); const r = respond(m); if (cb) cb(r); } } },
  };
  context.globalThis = context;
  vm.createContext(context);
  run(context, path.join(extDirOf(kind), "breath.js"));
  return { els, sent, replaced, calls, tick: () => tick() };
}

/** Painel do HUD (usado pelo proxy) com DOM mínimo, já aberto; devolve quem tem a classe pedida. */
function openHudPanel(kind, sites, activeRule) {
  const all = [];
  const makeNode = () => {
    const node = {
      children: [], style: {}, className: "", _text: "",
      get textContent() { return node._text; },
      set textContent(v) { node._text = String(v ?? ""); node.children.length = 0; },
      get firstElementChild() { return node.children[0] || null; },
      classList: {
        list: () => node.className.split(/\s+/).filter(Boolean),
        contains: (c) => node.classList.list().includes(c),
        add: (c) => { if (!node.classList.contains(c)) node.className += ` ${c}`; },
        remove: (c) => { node.className = node.classList.list().filter((x) => x !== c).join(" "); },
        toggle: (c, on = !node.classList.contains(c)) => (on ? node.classList.add(c) : node.classList.remove(c)),
      },
      getBoundingClientRect: () => ({ left: 0, top: 0, right: 100, bottom: 30, width: 100, height: 30 }),
      setAttribute() {}, removeAttribute() {}, getAttribute: () => null, removeEventListener() {},
      addEventListener: (evt, fn) => { node[`on_${evt}`] = fn; },
      querySelector: () => null, querySelectorAll: () => [], contains: () => false, removeChild() {}, remove() {},
      appendChild: (c) => { node.children.push(c); c.parentNode = node; c.isConnected = true; return c; },
      attachShadow: () => (node.shadowRoot = makeNode()),
    };
    all.push(node);
    return node;
  };
  const store = { getItem: () => null, setItem() {}, removeItem() {} };
  const window = { innerWidth: 1000, innerHeight: 800, location: { hostname: "example.org" }, addEventListener() {}, removeEventListener() {} };
  window.top = window.self = window;
  const context = {
    console, URL, window, setTimeout: safeTimeout, clearTimeout, setInterval: () => 0, clearInterval() {},
    sessionStorage: store, localStorage: store,
    document: {
      body: makeNode(), documentElement: makeNode(), hidden: false, createElement: makeNode, createElementNS: makeNode,
      addEventListener() {}, removeEventListener() {}, querySelector: () => null,
    },
  };
  context.globalThis = context;
  vm.createContext(context);
  run(context, path.join(extDirOf(kind), "focus_filters_core.js"));
  run(context, path.join(extDirOf(kind), "focus_hud_panel.js"));
  const hud = context.ChronosHudPanel.create({
    source: "extension", getHost: () => "example.org", getInitialFilters: () => ({}),
    onApplyFilters() {}, onSaveFilters() {}, onRequestStatus: (cb) => cb({ success: true, isConnected: true, sites }),
  });
  hud.ensureMounted();
  hud.updateRule(activeRule);
  const byClass = (c) => all.filter((n) => n.classList.contains(c));
  byClass("c-pill-main")[0].on_click({ stopPropagation() {}, preventDefault() {} });
  assert.equal(hud.isPanelOpen(), true);
  return { byClass };
}

/** Texto do selo do popup para a aba https://example.org/ . */
function popupPill(kind, sites, { fetched = [], serverUrl } = {}) {
  const els = {};
  const el = () => ({
    style: {}, classList: { toggle() {}, add() {}, remove() {} }, addEventListener() {}, appendChild() {},
    querySelectorAll: () => [], setAttribute() {}, removeAttribute() {},
  });
  let boot;
  const context = {
    console, URL, setTimeout: safeTimeout, clearTimeout, setInterval: () => 0, clearInterval() {},
    fetch: async (u) => { fetched.push(String(u)); throw new Error("offline"); },
    window: { addEventListener() {} },
    document: {
      body: el(), createElement: el, createTextNode: el, addEventListener: (_e, fn) => (boot = fn),
      getElementById: (id) => (els[id] = els[id] || el()),
    },
    chrome: {
      runtime: {
        lastError: null, onMessage: { addListener() {} },
        sendMessage: (m, cb) => cb(m.type === "GET_STATUS" ? { isConnected: sites.length > 0, sites, serverUrl } : null),
      },
      storage: { local: { get: (_k, cb) => cb({}) } },
      tabs: {
        query: (_q, cb) => cb([{ id: 1, url: "https://example.org/", title: "" }]),
        sendMessage: (_i, _m, cb) => cb(null),
      },
    },
  };
  context.globalThis = context;
  vm.createContext(context);
  run(context, path.join(extDirOf(kind), "popup.js"));
  boot();
  return els["tab-status-pill"].innerText;
}

for (const kind of ["chrome", "firefox"]) {
  describe(`Bugs de bloqueio (${kind})`, () => {
    test("H1 BREATH-INVALID: a página nunca navega sozinha para a tela de respiro; quem navega é o background", async () => {
      const breathUrl = `${originOf(kind)}/breath.html?entity=r`;
      const page = loadContent(kind, {
        href: "https://example.org/",
        respond: (m) => (m.type === "CHECK_URL" ? { requiresBreath: true, breathUrl, rule: rule() } : null),
      });
      assert.deepEqual(page.replaced, [], "navegação iniciada pela página para chrome-extension:// cai em chrome-extension://invalid");

      const bg = await loadBackground(kind, { fetchImpl: api({ sites: [rule({ breathSeconds: 10, requiresBreath: true })], check: {} }) });
      const tab = { id: 7, active: true, title: "", url: "https://example.org/" };
      bg.tabs.set(7, tab);
      await bg.send({ type: "CHECK_URL", url: tab.url, title: "", focused: true }, { tab });
      await wait(10);
      assert.equal(bg.updates.length, 1);
      assert.ok(bg.updates[0].url.startsWith(`${originOf(kind)}/breath.html?entity=r`));
    });

    test("H1b CHECK_URL atrasado não leva ao respiro uma aba que já está em outro site", async () => {
      const bg = await loadBackground(kind, { fetchImpl: api({ sites: [rule({ breathSeconds: 10, requiresBreath: true })], check: {} }) });
      const tab = { id: 7, active: true, title: "", url: "https://other.net/" };
      bg.tabs.set(7, tab);
      await bg.send({ type: "CHECK_URL", url: "https://example.org/", title: "", focused: true }, { tab });
      await wait(10);
      assert.deepEqual(bg.updates, []);
    });

    test("H2 Desistir com histórico: não volta para o site (que pediria outro respiro); vai para about:blank", () => {
      const p = loadBreathPage(kind, { historyLength: 3, respond: () => ({ success: true }) });
      p.els["btn-give-up"].click();
      assert.equal(p.calls.back, 0);
      assert.deepEqual(p.replaced, ["about:blank"]);
    });

    test("H2b Desistir com o app fora do ar também sai da tela", () => {
      const p = loadBreathPage(kind, { respond: () => { throw new Error("context invalidated"); } });
      p.els["btn-give-up"].click();
      assert.deepEqual(p.replaced, ["about:blank"]);
    });

    test("H3 respiro iniciado com o app reiniciando: Abrir registra o início de novo em vez de falhar para sempre", () => {
      let up = false;
      let started = false;
      const p = loadBreathPage(kind, {
        respond: (m) => {
          if (!up) return { success: false };
          if (m.type === "CHRONOS_BREATH_START") return { success: (started = true) };
          return started ? { success: true } : { success: false, message: "Respiro não iniciado." };
        },
      });
      p.tick();
      p.tick();
      up = true;
      p.els["btn-open"].click();
      assert.deepEqual(p.replaced, [], "sem início registrado o servidor não libera");
      p.els["btn-open"].click();
      assert.deepEqual(p.replaced, ["https://example.org/"]);
    });

    test("H3b duas abas no respiro: a 2ª abre com a tolerância já concedida pela 1ª", async () => {
      const state = {
        sites: [rule({ breathSeconds: 10, requiresBreath: true })],
        complete: { success: true, graceUntil: Math.floor(Date.now() / 1000) + 600 },
      };
      const bg = await loadBackground(kind, { fetchImpl: api(state) });
      assert.equal((await bg.send({ type: "CHRONOS_BREATH_COMPLETE", entityId: "r" })).success, true);
      state.complete = { success: false, message: "Respiro não iniciado." };
      assert.equal((await bg.send({ type: "CHRONOS_BREATH_COMPLETE", entityId: "r" })).success, true);
      assert.notEqual((await bg.send({ type: "CHRONOS_BREATH_COMPLETE", entityId: "outra" })).success, true);
    });

    test("H4 /api/status pedido antes do Abrir e respondido depois não apaga a tolerância", async () => {
      const state = {
        sites: [rule({ breathSeconds: 10, requiresBreath: true })],
        complete: { success: true, graceUntil: Math.floor(Date.now() / 1000) + 600 },
      };
      const bg = await loadBackground(kind, { fetchImpl: api(state) });
      let release;
      state.statusGate = new Promise((r) => (release = r));
      const slowSync = bg.context.syncWithChronos();
      await wait(10);
      await bg.send({ type: "CHRONOS_BREATH_COMPLETE", entityId: "r" });
      bg.tabs.set(1, { id: 1, active: true, title: "", url: "https://example.org/" });
      state.statusGate = null;
      release();
      await slowSync;
      assert.deepEqual(bg.updates, [], "a aba recém-aberta não pode voltar para o respiro");
    });

    test("H5 regra fora do dia ativo (isBlocked:false, 0 s restantes) não bloqueia", async () => {
      const bg = await loadBackground(kind, { fetchImpl: api({ sites: [rule({ isBlocked: false, remainingSeconds: 0 })] }) });
      bg.navigate(1, "https://example.org/");
      await wait(20);
      assert.deepEqual(bg.updates, []);
      assert.equal(bg.context.matchBlockedRule("https://example.org/"), null);
    });

    test("H5b isBlocked:true com tempo restante bloqueia (foco, janela, bloqueio total)", async () => {
      const bg = await loadBackground(kind, { fetchImpl: api({ sites: [rule({ isBlocked: true })] }) });
      bg.navigate(1, "https://example.org/");
      await wait(20);
      assert.match(bg.updates[0].url, /\/blocked\?entity=r&/);
    });

    test("H6 duas regras para o mesmo site: a bloqueada vale mesmo vindo depois da liberada", async () => {
      const sites = [rule({ entityId: "a_livre" }), rule({ entityId: "b_bloq", isBlocked: true, remainingSeconds: 0 })];
      const bg = await loadBackground(kind, { fetchImpl: api({ sites, check: { blocked: false, entityId: "a_livre", remainingSeconds: 600 } }) });
      bg.navigate(1, "https://example.org/");
      await wait(20);
      assert.equal(bg.updates.length, 1);
      assert.match(bg.updates[0].url, /\/blocked\?entity=b_bloq&/);
    });

    test("H7 site da lista branca dentro de grupo esgotado: volta para o site e o polling não bloqueia de novo", async () => {
      const state = {
        sites: [rule({ isBlocked: true, remainingSeconds: 0 })],
        check: { blocked: false, whitelisted: true },
      };
      const bg = await loadBackground(kind, { fetchImpl: api(state) });
      const url = "https://example.org/docs";
      bg.navigate(1, url);
      await wait(20);
      assert.equal(bg.tabs.get(1).url, url, `aba ficou em ${bg.tabs.get(1).url}`);
      const n = bg.updates.length;
      bg.context.checkOpenTabsAgainstBlockedRules();
      bg.navigate(1, url);
      await wait(20);
      assert.equal(bg.updates.length, n, "não pode alternar entre o site e a tela de bloqueio");
      // Outra página do mesmo grupo, não liberada, continua bloqueada.
      state.check = { blocked: true, entityId: "r", remainingSeconds: 0 };
      bg.navigate(2, "https://example.org/outra");
      await wait(20);
      assert.match(bg.tabs.get(2).url, /\/blocked\?/);
    });

    test("H7b saiu da lista branca: aba aberta (mesmo em 2º plano) é reconferida e bloqueada", async () => {
      const state = { sites: [rule({ isBlocked: true, remainingSeconds: 0 })], check: { blocked: false, whitelisted: true } };
      const bg = await loadBackground(kind, { fetchImpl: api(state) });
      const url = "https://example.org/docs";
      bg.navigate(1, url);
      await wait(20);
      assert.equal(bg.tabs.get(1).url, url);
      bg.tabs.set(1, { ...bg.tabs.get(1), active: false });
      state.check = { blocked: true, entityId: "r", remainingSeconds: 0 };
      const realNow = Date.now;
      const at = realNow() + 6000;
      vm.runInContext("Date", bg.context).now = () => at;
      bg.context.checkOpenTabsAgainstBlockedRules();
      await wait(20);
      assert.match(bg.tabs.get(1).url, /\/blocked\?/);
    });

    test("H8 Voltar (bfcache) para página +18 já bloqueada bloqueia de novo", () => {
      const href = "https://www.reddit.com/over18?dest=x";
      const page = loadContent(kind, {
        href,
        respond: (m) => (m.type === "GET_FOCUS_FILTERS" ? { filters: { rdBlockNsfw: true }, revision: 1 } : null),
      });
      const blocks = () => page.sent.filter((m) => m.type === "BLOCK_ADULT_PAGE").length;
      page.fire("chronos-x-sensitive", { detail: "{}" });
      page.fire("chronos-x-sensitive", { detail: "{}" });
      assert.equal(blocks(), 1, "uma vez por carregamento");
      page.fire("pageshow", { persisted: false });
      assert.equal(blocks(), 1);
      page.fire("pageshow", { persisted: true });
      assert.equal(blocks(), 2, "página restaurada do bfcache ficou liberada");
    });

    test("H8b Voltar (bfcache) para página cheia de imagens +18: resetReport faz bloquear de novo", async () => {
      const { createImageNsfwFilter } = require(path.join(extDirOf(kind), "focus_filters_core.js"));
      const filter = createImageNsfwFilter();
      const imgs = [1, 2, 3, 4].map((n) => {
        const a = {};
        return { src: `https://img.example/${n}.jpg`, getAttribute: (k) => a[k] || null, setAttribute: (k, v) => (a[k] = v) };
      });
      let blocks = 0;
      const apply = () =>
        filter.apply({ imageAi: true }, {
          document: { getElementById: () => ({}), querySelectorAll: (q) => (q === "img" ? imgs : []) },
          location: { href: "https://example.net/", hostname: "example.net" },
          classify: async () => ({ nsfw: true }),
          onBlockPage: () => (blocks += 1),
        });
      apply();
      await wait(5);
      apply();
      assert.equal(blocks, 1, "uma vez por carregamento");
      filter.resetReport();
      apply();
      assert.equal(blocks, 2);
    });

    test("H5c/H6b popup mostra a mesma decisão do bloqueio", async () => {
      const pillFor = (sites) => popupPill(kind, sites);
      assert.match(pillFor([rule({ isBlocked: false, remainingSeconds: 0 })]), /^Tempo restante/);
      assert.equal(pillFor([rule({ entityId: "a" }), rule({ entityId: "b", isBlocked: true })]), "BLOQUEADO");
    });

    test("H9 veredito lento de jogo não derruba a página para onde a aba já foi", async () => {
      let release;
      const state = {
        filters: { launcherFilterEnabled: true, launcherBlockedTags: ["Hentai"], launcherBlockedNames: [] },
        resolve: { success: true, results: [{ id: "nav", blocked: true, title: "Jogo" }] },
        resolveGate: new Promise((r) => (release = r)),
      };
      const bg = await loadBackground(kind, { fetchImpl: api(state) });
      const game = "https://store.steampowered.com/app/12345/Jogo_X/";
      bg.navigate(1, game);
      bg.navigate(2, game);
      await wait(10);
      bg.navigate(1, "https://example.net/trabalho");
      release();
      await wait(20);
      assert.equal(bg.tabs.get(1).url, "https://example.net/trabalho");
      assert.match(bg.tabs.get(2).url, /\/blocked\?entity=launcher_filter/);
    });

    test("H10 navegador reiniciado com o app fora do ar mantém o filtro +18 local (imagens e busca segura)", async () => {
      const storage = {};
      const adultFilter = { enabled: true, imageAi: true, safeSearch: true, allowlist: [] };
      await loadBackground(kind, { storage, fetchImpl: api({ adultFilter }) });
      const bg = await loadBackground(kind, { storage, fetchImpl: async () => { throw new Error("ECONNREFUSED"); } });
      const resp = await bg.send({ type: "CHECK_URL", url: "https://example.net/", title: "" });
      assert.equal(resp.adultFilter && resp.adultFilter.imageAi, true);
      bg.navigate(1, "https://www.google.com/search?q=x");
      assert.match(bg.updates[0] ? bg.updates[0].url : "", /safe=active/);
    });

    test("R2-1 painel do HUD: vale o isBlocked do servidor (regra fora do dia ativo tem 0 s e não está bloqueada)", () => {
      const cases = [
        [{ isBlocked: false, remainingSeconds: 0 }, false],
        [{ isBlocked: true, remainingSeconds: 600 }, true],
        [{ isBlocked: undefined, remainingSeconds: 0 }, true],
        [{ isBlocked: undefined, remainingSeconds: 600 }, false],
      ];
      for (const [over, blocked] of cases) {
        const { byClass } = openHudPanel(kind, [rule(over)], rule(over));
        const what = JSON.stringify(over);
        assert.equal(byClass("c-site-badge").at(-1).textContent === "BLOQUEADO", blocked, `lista ${what}`);
        assert.equal(byClass("c-hero-clock").at(-1).textContent === "BLOQUEADO", blocked, `destaque ${what}`);
        assert.equal(byClass("c-hero").at(-1).classList.contains("is-blocked"), blocked, `cartão ${what}`);
      }
    });

    const loadCore = () => {
      const context = { console, URL };
      context.globalThis = context;
      vm.createContext(context);
      run(context, path.join(extDirOf(kind), "focus_filters_core.js"));
      return context.ChronosFocusCore;
    };

    test("R2-2 filtro de cada serviço só no host dele ou em subdomínio", () => {
      const core = loadCore();
      const services = [
        ["youtube.com", { ytBlockShorts: true }, ["www.youtube.com", "m.youtube.com"], ["notyoutube.com", "youtube.com.evil.net"]],
        ["youtu.be", { ytBlockShorts: true }, ["www.youtu.be"], ["youtu.berlin"]],
        ["instagram.com", { igBlockReels: true }, ["www.instagram.com"], ["myinstagram.com"]],
        ["tiktok.com", { ttBlockFeed: true }, ["www.tiktok.com"], ["nottiktok.com"]],
        ["reddit.com", { rdBlockNsfw: true, rdBlockFeed: true }, ["old.reddit.com"], ["notreddit.com"]],
        ["x.com", { twBlockFeed: true }, ["www.x.com", "mobile.twitter.com", "twitter.com"], ["www.netflix.com", "www.dropbox.com", "phoenix.com", "nottwitter.com"]],
        ["linkedin.com", { liBlockFeed: true }, ["www.linkedin.com"], ["notlinkedin.com"]],
      ];
      for (const [host, filters, yes, no] of services) {
        // "x.com." (ponto final) é o mesmo site: não pode virar atalho para fugir do filtro.
        for (const h of [host, `${host}.`, host.toUpperCase(), ...yes]) assert.notEqual(core.buildFocusCss(filters, h, "/").trim(), "", `${h} deve ser filtrado`);
        for (const h of no) assert.equal(core.buildFocusCss(filters, h, "/").trim(), "", `${h} não é ${host}`);
      }
      const o = "https://h";
      assert.equal(core.getRedirectTarget({ igBlockReels: true }, "myinstagram.com", "/reels/", o), null);
      assert.equal(core.getRedirectTarget({ igBlockReels: true }, "www.instagram.com.", "/reels/", o), `${o}/`);
      assert.equal(core.getRedirectTarget({ ytBlockShorts: true }, "notyoutube.com", "/shorts/a", o), null);
      const video = { muted: false, pause() {} };
      const doc = { querySelectorAll: () => [video] };
      assert.equal(core.pauseBlockedMedia({ ttBlockFeed: true }, "nottiktok.com", "/", doc), 0);
      assert.equal(core.pauseBlockedMedia({ ttBlockFeed: true }, "www.tiktok.com", "/", doc), 1);
    });

    test("R2-2b busca segura só no buscador de verdade", async () => {
      const { context } = await loadBackground(kind, { fetchImpl: api({}) });
      const go = context.computeSafeSearchRedirect;
      for (const u of ["https://notbing.com/search?q=a", "https://myduckduckgo.com/?q=a", "https://notyahoo.com/search?p=a", "https://google.example.net/search?q=a", "https://a.google.example.net/search?q=a"]) {
        assert.equal(go(u), null, u);
      }
      for (const u of ["https://www.bing.com/search?q=a", "https://cn.bing.com/search?q=a", "https://duckduckgo.com/?q=a", "https://br.search.yahoo.com/search?p=a", "https://www.google.com/search?q=a", "https://www.google.com.br/search?q=a", "https://google.co.uk/search?q=a", "https://images.google.pt/search?q=a", "https://www.google.com./search?q=a"]) {
        assert.match(String(go(u)), /safe=active|adlt=strict|kp=1|vm=r/, u);
      }
    });

    test("R2-3 caminho casa pelo segmento inteiro: perfis /reelsbrasil e /explorerio ficam livres", () => {
      const core = loadCore();
      const ig = (p) => core.getRedirectTarget({ igBlockReels: true, igBlockFeed: true }, "www.instagram.com", p, "https://h");
      const yt = (p) => core.getRedirectTarget({ ytBlockShorts: true }, "www.youtube.com", p, "https://h");
      for (const p of ["/reelsbrasil", "/reelsbrasil/", "/reels.br/", "/reels_br/", "/explorerio/", "/explore.rio/", "/reelbrasil/"]) assert.equal(ig(p), null, p);
      for (const p of ["/reels", "/reels/", "/reels/C1/", "/REELS/", "/reel/C1/", "/explore", "/explore/", "/explore/tags/a/"]) assert.equal(ig(p), "https://h/", p);
      assert.equal(yt("/shortsbrasil"), null);
      for (const p of ["/shorts", "/shorts/", "/shorts/abc"]) assert.equal(yt(p), "https://h/", p);

      const media = (p) => core.pauseBlockedMedia({ igBlockReels: true, igBlockFeed: true }, "www.instagram.com", p, { querySelectorAll: () => [{ pause() {}, closest: () => ({}) }] });
      assert.deepEqual(["/reelsbrasil/", "/explorerio/", "/reels/", "/reel/a/", "/explore/", "/"].map(media), [0, 0, 1, 1, 1, 1]);

      const css = core.buildFocusCss({ igBlockReels: true, igBlockFeed: true }, "www.instagram.com", "/")
        + core.buildFocusCss({ ytBlockShorts: true }, "www.youtube.com", "/");
      const prefixes = [...css.matchAll(/(?:href|data-chronos-path)\^="([^"]+)"/g)].map((m) => m[1]);
      const exact = [...css.matchAll(/(?:href|data-chronos-path)="([^"]+)"/g)].map((m) => m[1]);
      const hidden = (href) => prefixes.some((x) => href.startsWith(x)) || exact.includes(href);
      for (const h of ["/reelsbrasil/", "/explorerio/", "/shortsbrasil"]) assert.equal(hidden(h), false, `link ${h} não deve sumir`);
      for (const h of ["/reels", "/reels/", "/reels?x=1", "/reel/a/", "/explore", "/explore/", "/explore?x=1", "/shorts", "/shorts/a", "/shorts?x=1"]) assert.equal(hidden(h), true, `link ${h} deve sumir`);
    });

    test("R2-4 app fora do ar: poucas tentativas e gravações, cache segue bloqueando, e o bloqueio volta em <= 5 s", async () => {
      for (const refusalMs of [0, 1000]) {
        // Quanto tempo depois da queda o app volta: varre fases diferentes da espera.
        for (const downMs of [10000, 11000, 12000, 13500, 60000, 61700]) {
          const clock = virtualClock();
          const state = { sites: [rule({ entityId: "velha", pattern: "velho.org", isBlocked: true })] };
          const online = api(state);
          let up = true;
          let calls = 0;
          const fetchImpl = async (url, init) => {
            calls += 1;
            if (up) return online(url, init);
            // No Windows a recusa em 127.0.0.1 demora: a espera conta depois dela.
            if (refusalMs) await new Promise((r) => clock.globals.setTimeout(r, refusalMs));
            throw new Error("ECONNREFUSED");
          };
          const bg = await loadBackground(kind, { fetchImpl, clock });
          await clock.advance(3000);
          bg.tabs.set(3, { id: 3, active: true, title: "", url: "https://novo.org/" });
          up = false;
          await clock.advance(3000);
          calls = 0;
          bg.writes.length = 0;
          await clock.advance(10000);
          const label = `recusa ${refusalMs} ms, fora ${downMs} ms`;
          assert.ok(calls <= 30, `${label}: ${calls} fetches em 10 s`);
          assert.ok(bg.writes.length <= 16, `${label}: ${bg.writes.length} gravações em 10 s`);
          assert.equal(bg.storage.isConnected, false);

          bg.navigate(1, "https://velho.org/");
          await clock.advance(0);
          assert.match(bg.tabs.get(1).url, /\/blocked\?/, `${label}: cache deve bloquear sem o app`);

          await clock.advance(downMs - 10000);
          state.sites = [rule({ entityId: "nova", pattern: "novo.org", isBlocked: true })];
          up = true;
          await clock.advance(5000);
          assert.match(bg.tabs.get(3).url, /\/blocked\?/, `${label}: bloqueio não voltou em 5 s`);
          assert.equal(bg.storage.isConnected, true);
        }
      }
    });

    test("R2-4b a linha do tempo guardada na queda chega depois que o app volta", async () => {
      const clock = virtualClock();
      const posted = [];
      let up = false;
      const bg = await loadBackground(kind, {
        clock,
        fetchImpl: async (url, init) => {
          if (!up) throw new Error("ECONNREFUSED");
          if (url.includes("nav-timeline")) posted.push(...JSON.parse(init.body).events);
          return api({})(url, init);
        },
      });
      bg.navigate(1, "https://example.org/a");
      await clock.advance(30000);
      up = true;
      await clock.advance(5000);
      assert.ok(posted.some((e) => e.event === "onBeforeNavigate" && e.url === "https://example.org/a"));
      posted.length = 0;
      bg.navigate(1, "https://example.org/b");
      await clock.advance(300);
      assert.ok(posted.some((e) => e.url === "https://example.org/b"), "depois do sucesso o envio volta a ser imediato");
    });

    // Mesma ordem do servidor (web_block_server_two_rules_test.dart), nas duas ordens da lista.
    const breathing = { breathSeconds: 10, requiresBreath: true };
    const inOneHour = () => Math.floor(Date.now() / 1000) + 3600;
    const winners = [
      ["bloqueada vence a que tem tempo", [{ remainingSeconds: 60 }, { remainingSeconds: 1200, isBlocked: true }], "blocked"],
      ["bloqueada vence a que pede respiro", [{ remainingSeconds: 60, ...breathing }, { remainingSeconds: 0, isBlocked: true }], "blocked"],
      ["respiro vence a de menor tempo", [{ remainingSeconds: 60 }, { remainingSeconds: 1200, ...breathing }], "breath"],
      ["duas pedem respiro: a de menor tempo", [{ remainingSeconds: 1800, ...breathing }, { remainingSeconds: 1200, ...breathing }], "breath"],
      ["menor tempo restante", [{ remainingSeconds: 1800 }, { remainingSeconds: 1200 }], "free"],
      ["parada hoje não esconde a que vale", [{ remainingSeconds: 0 }, { remainingSeconds: 1200 }], "free"],
      ["parada hoje com respiro não esconde a que vale", [{ remainingSeconds: 0, ...breathing }, { remainingSeconds: 1200 }], "free"],
      ["respiro em folga conta só pelo tempo", [{ remainingSeconds: 1800, ...breathing, breathGraceUntil: "folga" }, { remainingSeconds: 1200 }], "free"],
      ["em folga e com menos tempo: vence, sem pedir respiro", [{ remainingSeconds: 1800 }, { remainingSeconds: 1200, ...breathing, breathGraceUntil: "folga" }], "free"],
      ["folga vencida volta a pedir respiro", [{ remainingSeconds: 60 }, { remainingSeconds: 1200, ...breathing, breathGraceUntil: 1 }], "breath"],
      ["bloqueada de outro site não interfere", [{ remainingSeconds: 0, isBlocked: true, pattern: "other.org" }, { remainingSeconds: 1200 }], "free"],
    ];
    for (const [name, [lose, win], outcome] of winners) {
      test(`R3 ${name}`, async () => {
        const make = (entityId, over) =>
          rule({ entityId, ...over, ...(over.breathGraceUntil === "folga" ? { breathGraceUntil: inOneHour() } : {}) });
        const a = make("perde", lose);
        const b = make("vence", win);
        for (const sites of [[a, b], [b, a]]) {
          const order = sites.map((x) => x.entityId).join(",");
          const bg = await loadBackground(kind, { fetchImpl: api({ sites, check: {} }) });
          const url = "https://example.org/";
          bg.tabs.set(1, { id: 1, active: true, title: "", url });
          bg.context.updateBadge();
          assert.equal(bg.badges.at(-1), outcome === "blocked" ? "BLOQ" : "20m", `selo (${order})`);
          // A resposta do CHECK_URL é a regra que o painel flutuante mostra.
          const resp = await bg.send({ type: "CHECK_URL", url, title: "" });
          assert.equal(resp.rule.entityId, "vence", `painel (${order})`);
          assert.equal(resp.blocked, outcome === "blocked", order);
          assert.equal(resp.requiresBreath, outcome === "breath", order);
          bg.updates.length = 0;
          bg.navigate(1, url);
          const went = bg.updates.map((u) => u.url).join(" ");
          if (outcome === "free") assert.equal(went, "", order);
          else assert.match(went, outcome === "blocked" ? /\/blocked\?entity=vence/ : /breath\.html\?entity=vence/, order);
          const pill = popupPill(kind, sites);
          if (outcome === "blocked") assert.equal(pill, "BLOQUEADO", order);
          else assert.match(pill, /^Tempo restante: 20/, `popup (${order})`);
        }
      });
    }

    test("R3 empate: a primeira da lista; regra parada sozinha continua valendo", async () => {
      const ruleOf = async (sites) => {
        const bg = await loadBackground(kind, { fetchImpl: api({ sites, check: {} }) });
        return (await bg.send({ type: "CHECK_URL", url: "https://example.org/", title: "" })).rule.entityId;
      };
      assert.equal(await ruleOf([rule({ entityId: "a" }), rule({ entityId: "b" })]), "a");
      assert.equal(await ruleOf([rule({ entityId: "b" }), rule({ entityId: "a" })]), "b");
      assert.equal(await ruleOf([rule({ entityId: "parada", remainingSeconds: 0 })]), "parada");
    });

    test("R3 respiro concluído com duas regras: a aba abre e não volta ao respiro", async () => {
      const breath = rule({ entityId: "respira", remainingSeconds: 1200, ...breathing });
      const free = rule({ entityId: "livre", remainingSeconds: 60 });
      for (const sites of [[breath, free], [free, breath]]) {
        const state = { sites, check: {}, complete: { success: true, graceUntil: inOneHour() } };
        const bg = await loadBackground(kind, { fetchImpl: api(state) });
        const url = "https://example.org/";
        bg.navigate(1, url);
        assert.match(bg.tabs.get(1).url, /breath\.html\?entity=respira/);
        assert.equal((await bg.send({ type: "CHRONOS_BREATH_COMPLETE", entityId: "respira" })).success, true);
        bg.updates.length = 0;
        bg.navigate(1, url);
        bg.context.checkOpenTabsAgainstBlockedRules();
        // Depois o servidor confirma a folga no /api/status.
        state.sites = sites.map((x) => (x.entityId === "respira" ? { ...x, requiresBreath: false, breathGraceUntil: inOneHour() } : x));
        await bg.context.syncWithChronos();
        bg.navigate(1, url);
        await wait(10);
        assert.deepEqual(bg.updates, []);
        assert.equal(bg.tabs.get(1).url, url);
      }
    });

    test("R4 popup: com o app fora do ar só tenta a 4545, mesmo se mandarem usar a 5545", async () => {
      const fetched = [];
      popupPill(kind, [], { fetched, serverUrl: "http://127.0.0.1:5545" });
      await wait(20);
      assert.ok(fetched.some((u) => u.includes("/api/status")));
      assert.deepEqual(fetched.filter((u) => !u.startsWith("http://127.0.0.1:4545/")), []);
    });
  });
}
