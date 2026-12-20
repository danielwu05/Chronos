const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function loadSandbox(browserKind) {
  const isFirefox = browserKind === "firefox";
  const extDir = path.resolve(
    __dirname,
    isFirefox ? "../../chronos_extension_firefox" : "../../chronos_extension"
  );
  const extOrigin = isFirefox
    ? "moz-extension://chronos-test-id"
    : "chrome-extension://chronos-test-id";

  const tabUpdates = [];
  const fetchedUrls = [];
  const listeners = {
    onBeforeNavigate: [],
    onUpdated: [],
    onMessage: [],
  };

  const runtimeApi = {
    id: "chronos-test-id",
    lastError: null,
    getManifest: () => ({ version: "1.1.0", manifest_version: isFirefox ? 2 : 3 }),
    getURL: (p) => `${extOrigin}/${String(p || "").replace(/^\/+/, "")}`,
    sendMessage: () => Promise.resolve(null),
    onMessage: { addListener: (fn) => listeners.onMessage.push(fn) },
    onUpdateAvailable: { addListener: () => {} },
  };

  const storageArea = {
    get: (_keys, cb) => {
      if (typeof cb === "function") cb({});
      return Promise.resolve({});
    },
    set: (_items, cb) => {
      if (typeof cb === "function") cb();
      return Promise.resolve();
    },
    remove: (_keys, cb) => {
      if (typeof cb === "function") cb();
      return Promise.resolve();
    },
  };

  const chromeMock = {
    runtime: runtimeApi,
    storage: { local: storageArea, session: storageArea },
    tabs: {
      query: (_q, cb) => {
        if (typeof cb === "function") cb([]);
        return Promise.resolve([]);
      },
      get: (_id, cb) => {
        if (typeof cb === "function") cb(null);
        return Promise.resolve(null);
      },
      update: (tabId, props) => {
        tabUpdates.push({ tabId, props });
        return Promise.resolve();
      },
      sendMessage: () => Promise.resolve(),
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
    fetch: async (url) => {
      fetchedUrls.push(String(url));
      return { ok: true, status: 200, json: async () => ({}) };
    },
    importScripts: (file) => {
      const code = fs.readFileSync(path.join(extDir, file), "utf8");
      vm.runInContext(code, context, { filename: file });
    },
  };

  if (isFirefox) {
    context.browser = {
      runtime: { ...runtimeApi, getBrowserInfo: async () => ({ name: "Firefox" }) },
      extension: chromeMock.extension,
      tabs: chromeMock.tabs,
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

  return { context, extOrigin, extDir, tabUpdates, fetchedUrls, listeners };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`SELF-BLOCK (${browserKind})`, () => {
    test("regras contra 127.0.0.1, localhost:5545 e páginas da extensão nunca bloqueiam nem redirecionam", async () => {
      const { context, extOrigin, tabUpdates, fetchedUrls, listeners } = loadSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      vm.runInContext(
        `cachedSites = [{
          entityId: "self_site",
          displayName: "Local",
          targetType: "SITE",
          pattern: "127.0.0.1,localhost:5545,http://127.0.0.1:5545/blocked,breath.html,popup.html,classifier.html",
          isBlocked: true,
          remainingSeconds: 0,
          dailyQuotaSeconds: 0,
          breathSeconds: 10,
          requiresBreath: true
        }];`,
        context
      );

      const ownUrls = [
        "http://127.0.0.1:4545/",
        "http://127.0.0.1:5545/blocked?entity=self_site",
        "http://127.0.0.1:5545/blocked.html",
        "http://localhost:4545/blocked",
        "http://localhost:5545/",
        "http://localhost:5546/",
        `${extOrigin}/breath.html?entity=yt&secs=5`,
        `${extOrigin}/popup.html`,
        `${extOrigin}/classifier.html`,
      ];

      for (const u of ownUrls) {
        assert.equal(context.isChronosLocalUrl(u) || context.isOwnExtensionPageUrl(u), true, u);
        assert.equal(context.matchBlockedRule(u, "Chronos"), null, u);
        assert.equal(context.matchBreathRule(u, "Chronos"), null, u);
        tabUpdates.length = 0;
        fetchedUrls.length = 0;
        for (const fn of listeners.onBeforeNavigate) {
          fn({ frameId: 0, tabId: 77, url: u });
        }
        assert.equal(tabUpdates.length, 0, `${u} não pode redirecionar`);
        assert.equal(
          fetchedUrls.filter((f) => f.includes("/api/check")).length,
          0,
          `${u} não pode disparar /api/check`
        );
      }
    });

    test("breath.js completa o respiro mesmo com estado de bloqueio para 127.0.0.1", () => {
      const { extDir } = loadSandbox(browserKind);
      const breath = require(path.join(extDir, "breath.js"));
      const st = breath.createBreathState({ entity: "yt", name: "YouTube", secs: 2, url: "https://youtube.com/" });
      assert.equal(breath.tickBreathState(st), 1);
      assert.equal(breath.tickBreathState(st), 0);
    });
  });
}
