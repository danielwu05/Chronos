const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const vm = require("node:vm");

const FROZEN_NOW = Date.UTC(2026, 11, 23, 12);

function loadBackgroundSandbox(browserKind, opts = {}) {
  const isFirefox = browserKind === "firefox";
  const extDir = opts.extDir || path.resolve(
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
    remove: (keys) => {
      for (const k of [].concat(keys)) delete storageData[k];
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
    Date: opts.DateImpl || Date,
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
        fetchImpl,
        // Relógio parado: dtMs não depende da carga da máquina.
        DateImpl: class extends Date {
          static now() {
            return FROZEN_NOW;
          }
        },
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
      assert.ok(timelinePosts[0].url.startsWith("http://127.0.0.1:4545/api/debug/nav-timeline"));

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
      assert.equal(events[idxNav].ts, FROZEN_NOW);
      assert.equal(events[idxNav].url, targetUrl);
      assert.equal(events[idxAttempt].port, 4545);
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
      let activePorts = new Set();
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
        fetchImpl,
      });
      await new Promise((r) => setTimeout(r, 15));

      // Caso 1: app fora do ar no início (tentativa falha), depois volta, e a aba mudou de URL (descasamento)
      activePorts = new Set([4545]);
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

    test("(b) a extensão normal nunca fala com o Chronos dev (5545), nem com essa porta salva no storage", async () => {
      const storageData = { chronosServerUrl: "http://127.0.0.1:5545" };
      let activePorts = new Set([5545]);
      const requestedUrls = [];
      const { context, listeners, setTab } = loadBackgroundSandbox(browserKind, {
        storageData,
        asyncStorageDelayMs: 10,
        fetchImpl: async (url) => {
          requestedUrls.push(String(url));
          const port = Number(new URL(String(url)).port);
          if (!activePorts.has(port)) throw new Error(`ECONNREFUSED :${port}`);
          return { ok: true, status: 200, json: async () => ({ sites: [] }) };
        },
      });
      // Pedido feito antes de o storage responder, com só o dev no ar: falha, não troca de porta.
      await assert.rejects(() => context.chronosFetch("http://127.0.0.1:4545/api/ping"));
      setTab({ id: 1, url: "https://example.com/" });
      for (const fn of listeners.onBeforeNavigate) fn({ frameId: 0, tabId: 1, url: "https://example.com/" });
      await new Promise((r) => setTimeout(r, 30));
      assert.equal("chronosServerUrl" in storageData, false, "a porta dev salva por versões antigas deve ser apagada");

      activePorts = new Set([4545, 5545]);
      const resp = await context.chronosFetch("http://127.0.0.1:4545/api/ping");
      assert.equal(resp.ok, true, "volta sozinha quando a 4545 volta");
      assert.ok(requestedUrls.length > 3);
      assert.deepEqual(requestedUrls.filter((u) => !u.startsWith("http://127.0.0.1:4545/")), []);
      assert.equal("chronosServerUrl" in storageData, false);
    });

    test("(b2) cópia dev (scripts/dev.sh --browser e scripts/qa/lbrowser.sh) usa só a 5545", async () => {
      const root = path.resolve(__dirname, "../..");
      const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "chronos-devcopy-"));
      try {
        // Árvore falsa: o trecho real do dev.sh, sem a chave .pem nem o perfil dev do usuário.
        const src = path.join(root, browserKind === "firefox" ? "chronos_extension_firefox" : "chronos_extension");
        fs.cpSync(src, path.join(tmp, "chronos_extension"), { recursive: true });
        fs.copyFileSync(path.join(root, "pubspec.yaml"), path.join(tmp, "pubspec.yaml"));
        // Mesmo recorte que o lbrowser.sh faz (se um dos dois mudar, este teste acusa).
        const cut = "sed -n '/^# Dev extension/,/^PY$/p'";
        assert.ok(fs.readFileSync(path.join(root, "scripts/qa/lbrowser.sh"), "utf8").includes(`${cut} "$ROOT/scripts/dev.sh"`));
        const snippet = execFileSync("bash", ["-c", `${cut} "$1"`, "_", path.join(root, "scripts/dev.sh")], { encoding: "utf8" });
        const devDir = path.join(tmp, "dev");
        execFileSync("bash", ["-c", `set -euo pipefail\n${snippet}`], { cwd: tmp, env: { ...process.env, ROOT: tmp, DEV_DIR: devDir } });
        const extDir = path.join(devDir, "extension");
        assert.match(JSON.parse(fs.readFileSync(path.join(extDir, "manifest.json"), "utf8")).name, /\(DEV\)$/);
        for (const f of ["background.js", "content.js", "popup.js"]) {
          const code = fs.readFileSync(path.join(extDir, f), "utf8");
          assert.ok(code.includes("http://127.0.0.1:5545"), `${f} deve apontar para a 5545`);
          assert.equal(/127\.0\.0\.1:454[56]/.test(code), false, `${f} ainda cita a porta do release`);
        }

        for (const chronosServerUrl of [undefined, "http://127.0.0.1:4545", "http://127.0.0.1:5545"]) {
          const requestedUrls = [];
          let up = false;
          const { context } = loadBackgroundSandbox(browserKind, {
            extDir,
            storageData: chronosServerUrl ? { chronosServerUrl } : {},
            fetchImpl: async (url) => {
              requestedUrls.push(String(url));
              if (!up) throw new Error("ECONNREFUSED");
              return { ok: true, status: 200, json: async () => ({ sites: [] }) };
            },
          });
          await new Promise((r) => setTimeout(r, 20));
          up = true;
          await context.syncWithChronos();
          assert.ok(requestedUrls.some((u) => u.includes("/api/status")));
          assert.deepEqual(requestedUrls.filter((u) => !u.startsWith("http://127.0.0.1:5545/")), []);
        }
      } finally {
        fs.rmSync(tmp, { recursive: true, force: true });
      }
    });

    test("(c) listener real onBeforeNavigate envia timeline automaticamente em <= 1s (sem flush manual) mesmo com o app voltando agora", async () => {
      // Cenário 1: app no ar, sem chamar flushNavTimeline()
      const timelinePosts1 = [];
      const { listeners: l1, setTab: setTab1 } = loadBackgroundSandbox(browserKind, {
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

      // Cenário 2: app fora do ar no início; quando volta, o envio acontece automaticamente em <= 1s
      let up2 = false;
      const timelinePosts2 = [];
      const { listeners: l2, setTab: setTab2 } = loadBackgroundSandbox(browserKind, {
        fetchImpl: async (url, init = {}) => {
          const urlStr = String(url);
          const port = Number(new URL(urlStr).port || 80);
          if (!up2) {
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
      up2 = true;
      setTab2({ id: 72, url: targetUrl });
      for (const fn of l2.onBeforeNavigate) {
        fn({ frameId: 0, tabId: 72, url: targetUrl });
      }
      await new Promise((r) => setTimeout(r, 400));
      const events2 = timelinePosts2.flatMap((p) => p.payload.events || []);
      assert.ok(
        events2.some((e) => e.event === "onBeforeNavigate"),
        `esperava envio automático depois de o app voltar, recebeu: ${JSON.stringify(events2)}`
      );

      // Cenário 3: Service Worker MV3 suspende timers de 250ms (dropLongTimeouts) -> envio ainda deve ocorrer
      const timelinePosts3 = [];
      const { listeners: l3, setTab: setTab3 } = loadBackgroundSandbox(browserKind, {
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
      assert.equal(storage1.navTimelineBoot.url, "http://127.0.0.1:4545");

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
