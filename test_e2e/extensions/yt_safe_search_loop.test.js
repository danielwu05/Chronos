const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function loadBackgroundSandbox(browserKind) {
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
  const storageData = {};
  let dynamicRules = [];
  const dnrCalls = [];

  const runtimeApi = {
    lastError: null,
    getManifest: () => ({ version: "1.1.0" }),
    getURL: (p) => `${extOrigin}/${String(p || "").replace(/^\/+/, "")}`,
    sendMessage: () => Promise.resolve(null),
    onMessage: { addListener: () => {} },
    onUpdateAvailable: { addListener: () => {} },
  };

  const storageArea = {
    get: (_keys, cb) => {
      if (typeof cb === "function") cb({});
      return Promise.resolve({});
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
      onUpdated: { addListener: () => {} },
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
      onBeforeNavigate: { addListener: () => {} },
      onHistoryStateUpdated: { addListener: () => {} },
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
    declarativeNetRequest: {
      updateDynamicRules: (opts) => {
        dnrCalls.push(opts);
        const removeIds = new Set(opts.removeRuleIds || []);
        dynamicRules = dynamicRules.filter((r) => !removeIds.has(r.id));
        if (Array.isArray(opts.addRules)) {
          dynamicRules.push(...opts.addRules);
        }
        return Promise.resolve();
      },
      getDynamicRules: () => Promise.resolve(dynamicRules.slice()),
    },
  };

  const context = {
    console,
    URL,
    URLSearchParams,
    AbortController,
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
      const t = setTimeout(fn, ms, ...args);
      if (t && typeof t.unref === "function") t.unref();
      return t;
    },
    clearTimeout,
    setInterval: () => 0,
    clearInterval: () => {},
    chrome: chromeMock,
    fetch: async () => ({
      ok: true,
      status: 200,
      json: async () => ({}),
    }),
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
      declarativeNetRequest: chromeMock.declarativeNetRequest,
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
    extDir,
    setTab: (tab) => tabsById.set(tab.id, tab),
    getTabUpdates: () => tabUpdates,
    clearTabUpdates: () => {
      tabUpdates.length = 0;
    },
    getDynamicRules: () => dynamicRules,
    getDnrCalls: () => dnrCalls,
  };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`Extensão (${browserKind}) — YT-LOOP busca segura e trava de loop`, () => {
    test("1. URL do YouTube /results e /watch com safeSearch ligado: computeSafeSearchRedirect devolve null", () => {
      const { context } = loadBackgroundSandbox(browserKind);
      assert.equal(
        context.computeSafeSearchRedirect("https://www.youtube.com/results?search_query=lofi"),
        null
      );
      assert.equal(
        context.computeSafeSearchRedirect("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
        null
      );
    });

    test("2. Google /search sem safe continua redirecionando (regressão)", () => {
      const { context } = loadBackgroundSandbox(browserKind);
      const redirected = context.computeSafeSearchRedirect("https://www.google.com/search?q=flutter");
      assert.ok(redirected, "deve redirecionar Google /search sem safe");
      const parsed = new URL(redirected);
      assert.equal(parsed.searchParams.get("safe"), "active");
    });

    test("3. safeSearch ligado registra regra DNR modifyHeaders YouTube-Restrict: Strict; desligado remove", async () => {
      const { context, getDynamicRules } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      context.handleSseEventBlock(
        'event: chronos_update\ndata: {"adultFilter":{"safeSearch":true}}\n\n'
      );
      await new Promise((r) => setTimeout(r, 0));

      const rulesOn = JSON.parse(JSON.stringify(getDynamicRules()));
      assert.equal(rulesOn.length, 1, "deve registrar 1 regra dinâmica DNR com safeSearch ligado");
      const rule = rulesOn[0];
      assert.equal(rule.action.type, "modifyHeaders");
      assert.deepEqual(rule.action.requestHeaders, [
        { header: "YouTube-Restrict", operation: "set", value: "Strict" },
      ]);
      assert.deepEqual(
        [...rule.condition.requestDomains].sort(),
        ["m.youtube.com", "youtube-nocookie.com", "youtube.com", "youtubei.googleapis.com"].sort()
      );

      context.handleSseEventBlock(
        'event: chronos_update\ndata: {"adultFilter":{"safeSearch":false}}\n\n'
      );
      await new Promise((r) => setTimeout(r, 0));

      const rulesOff = getDynamicRules();
      assert.equal(rulesOff.length, 0, "deve remover a regra dinâmica DNR com safeSearch desligado");
    });

    test("4. Trava: 3 redirecionamentos de busca segura na mesma aba/URL-base em 10 s -> 3º não acontece e registra no nav_timeline", async () => {
      const { context, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      context.handleSseEventBlock(
        'event: chronos_update\ndata: {"adultFilter":{"safeSearch":true}}\n\n'
      );

      const url = "https://www.google.com/search?q=looptest";
      setTab({ id: 77, url });

      context.runNavigationEnforcement(77, url, "", null, "onBeforeNavigate");
      context.runNavigationEnforcement(77, url, "", null, "onUpdated");
      context.runNavigationEnforcement(77, url, "", null, "onHistoryStateUpdated");

      const updates = getTabUpdates();
      assert.equal(updates.length, 2, "3º redirecionamento na mesma aba/URL-base em 10 s deve ser bloqueado pela trava");

      const timeline = vm.runInContext("JSON.parse(JSON.stringify(navTimelineBuffer))", context);
      assert.ok(Array.isArray(timeline), "nav_timeline deve estar acessível");
      const guardEvent = timeline.find(
        (ev) => ev && (ev.event === "safe_search_loop_guard" || String(ev.path || "").includes("safeSearchLoopGuard"))
      );
      assert.ok(guardEvent, "trava deve registrar evento no nav_timeline");
    });

    test("5. Manifest da extensão contém permissão declarativeNetRequestWithHostAccess", () => {
      const { extDir } = loadBackgroundSandbox(browserKind);
      const manifest = JSON.parse(fs.readFileSync(path.join(extDir, "manifest.json"), "utf8"));
      assert.ok(
        Array.isArray(manifest.permissions) &&
          manifest.permissions.includes("declarativeNetRequestWithHostAccess"),
        `${browserKind} manifest.json deve incluir declarativeNetRequestWithHostAccess`
      );
    });

    test("6. applyServerVerdict também passa pela trava canSafeSearchRedirect", async () => {
      const { context, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      const url = "https://www.google.com/search?q=serververdictloop";
      const safeUrl = "https://www.google.com/search?q=serververdictloop&safe=active";
      setTab({ id: 88, url });

      const verdict = { blocked: false, safeSearchRedirect: safeUrl };
      const r1 = context.applyServerVerdict(88, url, verdict, "api_check");
      const r2 = context.applyServerVerdict(88, url, verdict, "api_check");
      const r3 = context.applyServerVerdict(88, url, verdict, "api_check");

      assert.equal(r1, true);
      assert.equal(r2, true);
      assert.equal(r3, false, "3º redirecionamento via applyServerVerdict deve ser bloqueado pela trava");
      assert.equal(getTabUpdates().length, 2);
    });
  });
}
