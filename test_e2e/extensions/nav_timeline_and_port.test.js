const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function loadBackgroundSandbox(browserKind, opts = {}) {
  const isFirefox = browserKind === "firefox";
  const extDir = path.resolve(
    __dirname,
    isFirefox ? "../../chronos_extension_firefox" : "../../chronos_extension"
  );
  const extOrigin = isFirefox
    ? "moz-extension://chronos-test-id"
    : "chrome-extension://chronos-test-id";

  const tabUpdates = [];
  const tabsById = new Map();
  const storageData = opts.storageData || {};
  const listeners = {
    onBeforeNavigate: [],
    onHistoryStateUpdated: [],
    onUpdated: [],
    onMessage: [],
  };

  const runtimeApi = {
    lastError: null,
    getManifest: () => ({ version: "1.1.0" }),
    getURL: (p) => `${extOrigin}/${String(p || "").replace(/^\/+/, "")}`,
    sendMessage: () => Promise.resolve(null),
    onMessage: { addListener: (fn) => listeners.onMessage.push(fn) },
    onUpdateAvailable: { addListener: () => {} },
  };

  const storageArea = {
    get: (_keys, cb) => {
      const deliver = () => {
        if (typeof cb === "function") cb({ ...storageData });
      };
      if (opts.asyncStorageDelayMs && opts.asyncStorageDelayMs > 0) {
        setTimeout(deliver, opts.asyncStorageDelayMs);
      } else {
        deliver();
      }
      return Promise.resolve({ ...storageData });
    },
    set: (items, cb) => {
      Object.assign(storageData, items || {});
      if (typeof cb === "function") cb();
      return Promise.resolve();
    },
  };

  const chromeMock = {
    runtime: runtimeApi,
    storage: { local: storageArea, session: storageArea },
    tabs: {
      query: (_q, cb) => {
        const list = Array.from(tabsById.values());
        if (typeof cb === "function") cb(list);
        return Promise.resolve(list);
      },
      get: (tabId, cb) => {
        const tab = tabsById.get(tabId);
        if (!tab) {
          runtimeApi.lastError = { message: "No tab with id" };
          if (typeof cb === "function") cb(undefined);
          runtimeApi.lastError = null;
          return Promise.reject(new Error("No tab with id"));
        }
        if (typeof cb === "function") cb(tab);
        return Promise.resolve(tab);
      },
      update: (tabId, updateProperties) => {
        tabUpdates.push({ tabId, ...updateProperties });
        return Promise.resolve({ id: tabId, ...updateProperties });
      },
      onUpdated: { addListener: (fn) => listeners.onUpdated.push(fn) },
      onActivated: { addListener: () => {} },
      onRemoved: { addListener: () => {} },
    },
    windows: {
      getLastFocused: (_opts, cb) => {
        const win = { id: 1, focused: true };
        if (typeof cb === "function") cb(win);
        return Promise.resolve(win);
      },
      onRemoved: { addListener: () => {} },
    },
    webNavigation: {
      onBeforeNavigate: { addListener: (fn) => listeners.onBeforeNavigate.push(fn) },
      onHistoryStateUpdated: { addListener: (fn) => listeners.onHistoryStateUpdated.push(fn) },
    },
    alarms: {
      create: () => {},
      clear: () => {},
      onAlarm: { addListener: () => {} },
    },
    action: { setBadgeText: () => {}, setBadgeBackgroundColor: () => {} },
    browserAction: { setBadgeText: () => {}, setBadgeBackgroundColor: () => {} },
    extension: {
      isAllowedIncognitoAccess: (cb) => {
        if (typeof cb === "function") cb(false);
        return Promise.resolve(false);
      },
    },
  };

  const defaultFetch = async () => ({
    ok: true,
    status: 200,
    json: async () => ({}),
  });

  const context = {
    console,
    URL,
    URLSearchParams,
    AbortController,
    TextDecoder,
    Date,
    Math,
    JSON,
    Promise,
    Map,
    Set,
    Array,
    Object,
    String,
    Number,
    Boolean,
    RegExp,
    Error,
    setTimeout: (fn, ms, ...args) => {
      if (opts.dropLongTimeouts && Number(ms) >= 200) {
        return 0;
      }
      const t = setTimeout(fn, ms, ...args);
      if (t && typeof t.unref === "function") t.unref();
      return t;
    },
    clearTimeout,
    setInterval: () => 0,
    clearInterval: () => {},
    chrome: chromeMock,
    navigator: { userAgent: "Mozilla/5.0", userAgentData: { brands: [] } },
    fetch: opts.fetchImpl || defaultFetch,
    importScripts: (file) => {
      const code = fs.readFileSync(path.join(extDir, file), "utf8");
      vm.runInContext(code, context, { filename: file });
    },
  };

  if (isFirefox) {
    context.browser = {
      runtime: {
        ...runtimeApi,
        getBrowserInfo: async () => ({ name: "Firefox" }),
      },
      extension: chromeMock.extension,
    };
  }

  context.globalThis = context;
  vm.createContext(context);

  if (isFirefox) {
    const coreCode = fs.readFileSync(path.join(extDir, "focus_filters_core.js"), "utf8");
    vm.runInContext(coreCode, context, { filename: "focus_filters_core.js" });
  }

  const bgCode = fs.readFileSync(path.join(extDir, "background.js"), "utf8");
  vm.runInContext(bgCode, context, { filename: "background.js" });

  return {
    context,
    listeners,
    setTab: (tab) => tabsById.set(tab.id, tab),
    getTabUpdates: () => tabUpdates,
    clearTabUpdates: () => {
      tabUpdates.length = 0;
    },
    getStorageData: () => storageData,
  };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`Extensão (${browserKind}) — BP-LAT rodada 2: nav-timeline e porta lembrada`, () => {
    test("(a1) timeline registra a sequência completa de um bloqueio via /api/check e envia em lote para POST /api/debug/nav-timeline", async () => {
      const timelinePosts = [];
      const fetchCalls = [];
      const fetchImpl = async (url, init = {}) => {
        const urlStr = String(url);
        fetchCalls.push({ url: urlStr, method: init.method || "GET", body: init.body || null });
        if (urlStr.includes("/api/debug/nav-timeline")) {
          timelinePosts.push({ url: urlStr, method: init.method || "GET", payload: JSON.parse(init.body || "{}") });
          return { ok: true, status: 200, json: async () => ({ ok: true }) };
        }
        if (urlStr.includes("/api/check")) {
          return {
            ok: true,
            status: 200,
            json: async () => ({
              blocked: true,
              entityId: "g1",
              displayName: "Multi",
              targetType: "GROUP",
              remainingSeconds: 0,
            }),
          };
        }
        return { ok: true, status: 200, json: async () => ({ sites: [] }) };
      };

      const { context, listeners, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind, {
        storageData: { chronosServerUrl: "http://127.0.0.1:5545" },
        fetchImpl,
      });
      await new Promise((r) => setTimeout(r, 10));

      const targetUrl = "https://example.com/blocked-page";
      setTab({ id: 42, url: targetUrl });

      for (const fn of listeners.onBeforeNavigate) {
        fn({ frameId: 0, tabId: 42, url: targetUrl });
      }
      await new Promise((r) => setTimeout(r, 20));
      assert.equal(getTabUpdates().length, 1);

      assert.equal(typeof context.flushNavTimeline, "function", "flushNavTimeline deve existir");
      await context.flushNavTimeline();

      assert.ok(timelinePosts.length >= 1, "deve enviar lote para POST /api/debug/nav-timeline");
      assert.equal(timelinePosts[0].method, "POST");
      assert.ok(timelinePosts[0].url.startsWith("http://127.0.0.1:5545/api/debug/nav-timeline"));

      const events = timelinePosts.flatMap((p) => p.payload.events || []);
      const names = events.map((e) => e.event);

      const idxNav = names.indexOf("onBeforeNavigate");
      const idxFetchStart = names.indexOf("chronosFetch_start");
      const idxAttempt = names.indexOf("chronosFetch_attempt");
      const idxFetchEnd = names.indexOf("chronosFetch_end");
      const idxVerdict = names.indexOf("verdict_received");
      const idxWithTab = names.indexOf("withTabOnExpectedUrl");
      const idxRedirect = names.indexOf("redirectToBlockPage");

      assert.ok(idxNav >= 0, `faltou onBeforeNavigate em ${JSON.stringify(names)}`);
      assert.ok(idxFetchStart > idxNav, "chronosFetch_start deve vir depois de onBeforeNavigate");
      assert.ok(idxAttempt > idxFetchStart, "chronosFetch_attempt deve vir depois de chronosFetch_start");
      assert.ok(idxFetchEnd > idxAttempt, "chronosFetch_end deve vir depois de chronosFetch_attempt");
      assert.ok(idxVerdict > idxFetchEnd, "verdict_received deve vir depois de chronosFetch_end");
      assert.ok(idxWithTab > idxVerdict, "withTabOnExpectedUrl deve vir depois de verdict_received");
      assert.ok(idxRedirect > idxWithTab, "redirectToBlockPage deve vir depois de withTabOnExpectedUrl");

      assert.equal(events[idxNav].dtMs, 0);
      assert.equal(events[idxNav].url, targetUrl);
      assert.equal(events[idxAttempt].port, 5545);
      assert.equal(events[idxAttempt].ok, true);
      assert.equal(events[idxAttempt].error, null);
      assert.equal(events[idxVerdict].blocked, true);
      assert.equal(events[idxVerdict].entityId, "g1");
      assert.equal(events[idxWithTab].matched, true);
      assert.equal(events[idxWithTab].expectedUrl, targetUrl);
      assert.equal(events[idxWithTab].actualUrl, targetUrl);
      assert.ok(String(events[idxRedirect].path || "").includes("verdict"));
    });

    test("(a2) timeline registra erro de porta, descasamento em withTabOnExpectedUrl e caminhos cache / onUpdated / poll", async () => {
      const timelinePosts = [];
      let activePorts = new Set([5545]);
      const fetchImpl = async (url, init = {}) => {
        const urlStr = String(url);
        const u = new URL(urlStr);
        const port = Number(u.port || 80);
        if (!activePorts.has(port)) {
          throw new Error(`ECONNREFUSED :${port}`);
        }
        if (urlStr.includes("/api/debug/nav-timeline")) {
          timelinePosts.push(JSON.parse(init.body || "{}"));
          return { ok: true, status: 200, json: async () => ({ ok: true }) };
        }
        if (urlStr.includes("/api/check")) {
          return {
            ok: true,
            status: 200,
            json: async () => ({
              blocked: true,
              entityId: "g1",
              displayName: "Multi",
              targetType: "GROUP",
              remainingSeconds: 0,
            }),
          };
        }
        return { ok: true, status: 200, json: async () => ({ sites: [] }) };
      };

      const { context, listeners, setTab, getTabUpdates, clearTabUpdates } = loadBackgroundSandbox(browserKind, {
        storageData: { chronosServerUrl: "http://127.0.0.1:4545" },
        fetchImpl,
      });
      await new Promise((r) => setTimeout(r, 15));

      // Caso 1: tentativa falha na porta 4545 e cai na 5545, e aba mudou de URL (descasamento)
      const urlMismatch = "https://example.org/slow";
      setTab({ id: 50, url: "https://other.example/new" });
      for (const fn of listeners.onBeforeNavigate) {
        fn({ frameId: 0, tabId: 50, url: urlMismatch });
      }
      await new Promise((r) => setTimeout(r, 20));
      assert.equal(getTabUpdates().length, 0, "não deve redirecionar quando URL não casa");

      await context.flushNavTimeline();
      let events = timelinePosts.flatMap((p) => p.events || []);
      timelinePosts.length = 0;

      const failedAttempt = events.find((e) => e.event === "chronosFetch_attempt" && e.port === 4545);
      assert.ok(failedAttempt, "deve registrar tentativa com erro na porta 4545");
      assert.equal(failedAttempt.ok, false);
      assert.ok(String(failedAttempt.error || "").includes("ECONNREFUSED"));

      const mismatchEvt = events.find((e) => e.event === "withTabOnExpectedUrl" && e.tabId === 50);
      assert.ok(mismatchEvt, "deve registrar withTabOnExpectedUrl mesmo no descasamento");
      assert.equal(mismatchEvt.matched, false);
      assert.equal(mismatchEvt.expectedUrl, urlMismatch);
      assert.equal(mismatchEvt.actualUrl, "https://other.example/new");

      // Caso 2: caminhos de redirecionamento distintos: cache (onBeforeNavigate), onUpdated e poll periódico
      activePorts = new Set([5545]);
      context.updateCachedSitesFromVerdict("https://cached.example/", {
        blocked: true,
        entityId: "r_cache",
        displayName: "Cached",
        targetType: "SITE",
        pattern: "cached.example",
        remainingSeconds: 0,
      });

      clearTabUpdates();
      setTab({ id: 51, url: "https://cached.example/a" });
      for (const fn of listeners.onBeforeNavigate) {
        fn({ frameId: 0, tabId: 51, url: "https://cached.example/a" });
      }
      setTab({ id: 52, url: "https://cached.example/b" });
      for (const fn of listeners.onUpdated) {
        fn(52, { url: "https://cached.example/b" }, { id: 52, url: "https://cached.example/b", title: "" });
      }
      setTab({ id: 53, url: "https://cached.example/c" });
      context.checkOpenTabsAgainstBlockedRules();
      await new Promise((r) => setTimeout(r, 20));
      await context.flushNavTimeline();

      events = timelinePosts.flatMap((p) => p.events || []);
      const redirectPaths = events
        .filter((e) => e.event === "redirectToBlockPage")
        .map((e) => e.path);

      assert.ok(redirectPaths.some((p) => p === "onBeforeNavigate:cache"), `faltou onBeforeNavigate:cache em ${JSON.stringify(redirectPaths)}`);
      assert.ok(redirectPaths.some((p) => p === "onUpdated:cache"), `faltou onUpdated:cache em ${JSON.stringify(redirectPaths)}`);
      assert.ok(redirectPaths.some((p) => p === "poll:cache"), `faltou poll:cache em ${JSON.stringify(redirectPaths)}`);
    });

    test("(b) porta lembrada em storage é preservada em queda temporária e usada primeiro após reinício assíncrono", async () => {
      const persistentStorage = {};
      let activePorts = new Set([5545]);
      let requestedUrls = [];

      const makeFetch = () => async (url) => {
        const urlStr = String(url);
        requestedUrls.push(urlStr);
        const port = Number(new URL(urlStr).port || 80);
        if (!activePorts.has(port)) {
          throw new Error(`ECONNREFUSED :${port}`);
        }
        return { ok: true, status: 200, json: async () => ({ sites: [] }) };
      };

      // 1. Descobre 5545 e persiste
      const firstRun = loadBackgroundSandbox(browserKind, {
        storageData: persistentStorage,
        fetchImpl: makeFetch(),
      });
      await new Promise((r) => setTimeout(r, 20));
      assert.equal(persistentStorage.chronosServerUrl, "http://127.0.0.1:5545");

      // 2. Queda temporária de ambas as portas NÃO pode apagar 5545 voltando para 4545
      activePorts = new Set();
      await assert.rejects(() => firstRun.context.chronosFetch("http://127.0.0.1:4545/api/ping"));
      assert.equal(
        persistentStorage.chronosServerUrl,
        "http://127.0.0.1:5545",
        "queda total não deve sobrescrever a porta lembrada para 4545"
      );

      // 3. Reinício do service worker com storage preenchido e entrega assíncrona de storage.local.get
      activePorts = new Set([4545, 5545]);
      requestedUrls = [];
      const secondRun = loadBackgroundSandbox(browserKind, {
        storageData: persistentStorage,
        asyncStorageDelayMs: 10,
        fetchImpl: makeFetch(),
      });

      // Chamada imediata após reinício (antes do callback de storage.local.get completar)
      const resp = await secondRun.context.chronosFetch("http://127.0.0.1:4545/api/check?url=https%3A%2F%2Fexample.com");
      assert.equal(resp.ok, true);
      assert.ok(requestedUrls.length >= 1);
      assert.ok(
        requestedUrls.every((u) => u.startsWith("http://127.0.0.1:5545/")),
        `todas as chamadas pós-reinício devem ir direto para a porta lembrada 5545, mas foram: ${JSON.stringify(requestedUrls)}`
      );
      assert.ok(
        requestedUrls.some((u) => u.startsWith("http://127.0.0.1:5545/api/check")),
        `chamada /api/check pós-reinício deve usar 5545: ${JSON.stringify(requestedUrls)}`
      );
      assert.equal(
        requestedUrls.some((u) => u.startsWith("http://127.0.0.1:4545/")),
        false,
        `não deve sondar 4545 quando 5545 lembrada funciona: ${JSON.stringify(requestedUrls)}`
      );
    });

    test("(c) listener real onBeforeNavigate envia timeline automaticamente em <= 1s (sem flush manual) mesmo após fallback de porta", async () => {
      // Cenário 1: porta 5545 direta, sem chamar flushNavTimeline()
      const timelinePosts1 = [];
      const { listeners: l1, setTab: setTab1 } = loadBackgroundSandbox(browserKind, {
        storageData: { chronosServerUrl: "http://127.0.0.1:5545" },
        fetchImpl: async (url, init = {}) => {
          const urlStr = String(url);
          if (urlStr.includes("/api/debug/nav-timeline")) {
            timelinePosts1.push({ url: urlStr, payload: JSON.parse(init.body || "{}") });
            return { ok: true, status: 200, json: async () => ({ ok: true }) };
          }
          if (urlStr.includes("/api/check")) {
            return {
              ok: true,
              status: 200,
              json: async () => ({
                blocked: true,
                entityId: "g1",
                displayName: "Multi",
                targetType: "GROUP",
                remainingSeconds: 0,
              }),
            };
          }
          return { ok: true, status: 200, json: async () => ({ sites: [] }) };
        },
      });
      await new Promise((r) => setTimeout(r, 15));
      const targetUrl = "https://example.com/blocked-auto";
      setTab1({ id: 71, url: targetUrl });
      for (const fn of l1.onBeforeNavigate) {
        fn({ frameId: 0, tabId: 71, url: targetUrl });
      }
      await new Promise((r) => setTimeout(r, 400));
      const events1 = timelinePosts1.flatMap((p) => p.payload.events || []);
      assert.ok(
        events1.some((e) => e.event === "onBeforeNavigate"),
        `esperava envio automático de onBeforeNavigate em <=1s, recebeu: ${JSON.stringify(events1)}`
      );

      // Cenário 2: porta 4545 falha, cai para 5545, envio ainda acontece automaticamente em <= 1s
      const timelinePosts2 = [];
      const { listeners: l2, setTab: setTab2 } = loadBackgroundSandbox(browserKind, {
        storageData: { chronosServerUrl: "http://127.0.0.1:4545" },
        fetchImpl: async (url, init = {}) => {
          const urlStr = String(url);
          const port = Number(new URL(urlStr).port || 80);
          if (port !== 5545) {
            throw new Error(`ECONNREFUSED :${port}`);
          }
          if (urlStr.includes("/api/debug/nav-timeline")) {
            timelinePosts2.push({ url: urlStr, payload: JSON.parse(init.body || "{}") });
            return { ok: true, status: 200, json: async () => ({ ok: true }) };
          }
          if (urlStr.includes("/api/check")) {
            return {
              ok: true,
              status: 200,
              json: async () => ({
                blocked: true,
                entityId: "g1",
                displayName: "Multi",
                targetType: "GROUP",
                remainingSeconds: 0,
              }),
            };
          }
          return { ok: true, status: 200, json: async () => ({ sites: [] }) };
        },
      });
      await new Promise((r) => setTimeout(r, 15));
      setTab2({ id: 72, url: targetUrl });
      for (const fn of l2.onBeforeNavigate) {
        fn({ frameId: 0, tabId: 72, url: targetUrl });
      }
      await new Promise((r) => setTimeout(r, 400));
      const events2 = timelinePosts2.flatMap((p) => p.payload.events || []);
      assert.ok(
        events2.some((e) => e.event === "onBeforeNavigate"),
        `esperava envio automático após fallback de porta, recebeu: ${JSON.stringify(events2)}`
      );

      // Cenário 3: Service Worker MV3 suspende timers de 250ms (dropLongTimeouts) -> envio ainda deve ocorrer
      const timelinePosts3 = [];
      const { listeners: l3, setTab: setTab3 } = loadBackgroundSandbox(browserKind, {
        storageData: { chronosServerUrl: "http://127.0.0.1:5545" },
        dropLongTimeouts: true,
        fetchImpl: async (url, init = {}) => {
          const urlStr = String(url);
          if (urlStr.includes("/api/debug/nav-timeline")) {
            timelinePosts3.push({ url: urlStr, payload: JSON.parse(init.body || "{}") });
            return { ok: true, status: 200, json: async () => ({ ok: true }) };
          }
          if (urlStr.includes("/api/check")) {
            return {
              ok: true,
              status: 200,
              json: async () => ({
                blocked: true,
                entityId: "g1",
                displayName: "Multi",
                targetType: "GROUP",
                remainingSeconds: 0,
              }),
            };
          }
          return { ok: true, status: 200, json: async () => ({ sites: [] }) };
        },
      });
      await new Promise((r) => setTimeout(r, 15));
      setTab3({ id: 73, url: targetUrl });
      for (const fn of l3.onBeforeNavigate) {
        fn({ frameId: 0, tabId: 73, url: targetUrl });
      }
      await new Promise((r) => setTimeout(r, 50));
      const events3 = timelinePosts3.flatMap((p) => p.payload.events || []);
      assert.ok(
        events3.some((e) => e.event === "onBeforeNavigate"),
        `esperava envio automático mesmo sem timer de 250ms (MV3 SW), recebeu: ${JSON.stringify(events3)}`
      );
    });

    test("(d) diagnóstico em storage.local: navTimelineBoot, navTimelineDebug (150 -> 100, <=1x/s) e navTimelineLastFlush (200 e erro)", async () => {
      // 1. Boot grava navTimelineBoot
      let flushMode = "ok";
      const { context, getStorageData } = loadBackgroundSandbox(browserKind, {
        storageData: { chronosServerUrl: "http://127.0.0.1:5545" },
        fetchImpl: async (url) => {
          const urlStr = String(url);
          if (urlStr.includes("/api/debug/nav-timeline")) {
            if (flushMode === "error") {
              throw new Error("network down");
            }
            return { ok: true, status: 200, json: async () => ({ ok: true }) };
          }
          return { ok: true, status: 200, json: async () => ({ sites: [] }) };
        },
      });
      await new Promise((r) => setTimeout(r, 15));

      const storage1 = getStorageData();
      assert.ok(storage1.navTimelineBoot, "navTimelineBoot deve ser gravado no boot");
      assert.equal(typeof storage1.navTimelineBoot.ts, "number");
      assert.equal(storage1.navTimelineBoot.version, "1.1.0");
      assert.equal(storage1.navTimelineBoot.url, "http://127.0.0.1:5545");

      // 2. 150 eventos -> guarda últimas 100 entradas em navTimelineDebug (máx 1x/s)
      for (let i = 1; i <= 150; i += 1) {
        context.recordNavTimelineEvent("diag_evt", { navId: `n-${i}`, t0: Date.now(), tabId: 1, url: `https://example.com/${i}` }, { seq: i });
      }
      await new Promise((r) => setTimeout(r, 1100));

      const storage2 = getStorageData();
      assert.ok(Array.isArray(storage2.navTimelineDebug), "navTimelineDebug deve ser um array");
      assert.equal(storage2.navTimelineDebug.length, 100, "deve manter apenas as últimas 100 entradas");
      assert.equal(storage2.navTimelineDebug[0].seq, 51);
      assert.equal(storage2.navTimelineDebug[99].seq, 150);

      // 3a. Resultado do envio 200 aparece em navTimelineLastFlush
      assert.ok(storage2.navTimelineLastFlush, "navTimelineLastFlush deve existir após envio 200");
      assert.equal(typeof storage2.navTimelineLastFlush.ts, "number");
      assert.equal(storage2.navTimelineLastFlush.status, 200);
      assert.ok(storage2.navTimelineLastFlush.n > 0);

      // 3b. Resultado do envio com erro aparece em navTimelineLastFlush
      flushMode = "error";
      context.recordNavTimelineEvent("diag_err", { navId: "n-err", t0: Date.now(), tabId: 1, url: "https://example.com/err" });
      await context.flushNavTimeline();
      const storage3 = getStorageData();
      assert.ok(storage3.navTimelineLastFlush, "navTimelineLastFlush deve existir após erro");
      assert.equal(typeof storage3.navTimelineLastFlush.ts, "number");
      assert.match(String(storage3.navTimelineLastFlush.erro || ""), /network down|All ports failed/i);
      assert.ok(storage3.navTimelineLastFlush.n >= 1);
    });
  });
}
