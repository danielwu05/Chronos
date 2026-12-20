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

  let nowMs = 100000;
  const FakeDate = class extends Date {
    constructor(...args) {
      if (args.length === 0) super(nowMs);
      else super(...args);
    }
    static now() {
      return nowMs;
    }
  };

  const tabUpdates = [];
  const tabsById = new Map();
  const messageListeners = [];
  const apiCheckCalls = [];
  let checkFetchHandler = async () => ({
    ok: true,
    status: 200,
    json: async () => ({ blocked: false }),
  });

  const runtimeApi = {
    lastError: null,
    getManifest: () => ({ version: "1.1.0" }),
    getURL: (p) => `${extOrigin}/${String(p || "").replace(/^\/+/, "")}`,
    sendMessage: () => Promise.resolve(null),
    onMessage: {
      addListener: (fn) => {
        if (typeof fn === "function") messageListeners.push(fn);
      },
    },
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
  };

  const context = {
    console,
    URL,
    URLSearchParams,
    AbortController,
    Date: FakeDate,
    Math,
    JSON,
    Promise,
    Set,
    Map,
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
    importScripts: (...files) => {
      for (const file of files) {
        const code = fs.readFileSync(path.join(extDir, file), "utf8");
        vm.runInContext(code, context, { filename: file });
      }
    },
    fetch: async (url) => {
      const u = String(url);
      if (u.includes("/api/check")) {
        apiCheckCalls.push(u);
        return checkFetchHandler(u);
      }
      if (u.includes("/api/status")) {
        return {
          ok: true,
          status: 200,
          json: async () => ({
            sites: [],
            focusFilters: {},
            adultFilter: {},
            port: 4545,
          }),
        };
      }
      return { ok: true, status: 200, json: async () => ({}) };
    },
    chrome: chromeMock,
  };
  context.globalThis = context;
  if (isFirefox) {
    context.browser = {
      runtime: {
        ...runtimeApi,
        getBrowserInfo: async () => ({ name: "Firefox" }),
      },
      extension: chromeMock.extension,
    };
  }
  vm.createContext(context);
  if (isFirefox) {
    const coreCode = fs.readFileSync(
      path.join(extDir, "focus_filters_core.js"),
      "utf8"
    );
    vm.runInContext(coreCode, context, { filename: "focus_filters_core.js" });
  }

  const bgCode = fs.readFileSync(path.join(extDir, "background.js"), "utf8");
  vm.runInContext(bgCode, context, { filename: "background.js" });

  function dispatchCheckUrl(tabId, url, title = "", focused = true) {
    return new Promise((resolve) => {
      const tab = tabsById.get(tabId) || { id: tabId, url, active: true };
      let responded = false;
      for (const listener of messageListeners) {
        const ret = listener(
          { type: "CHECK_URL", url, title, focused },
          { tab },
          (resp) => {
            responded = true;
            resolve(resp);
          }
        );
        if (ret === true) return;
      }
      if (!responded) resolve(undefined);
    });
  }

  return {
    context,
    tabsById,
    tabUpdates,
    apiCheckCalls,
    extOrigin,
    advanceTime: (ms) => {
      nowMs += ms;
    },
    setCheckFetchHandler: (fn) => {
      checkFetchHandler = fn;
    },
    dispatchCheckUrl,
  };
}

const flush = (ms = 20) => new Promise((r) => setTimeout(r, ms));

for (const browserKind of ["chrome", "firefox"]) {
  describe(`${browserKind} /api/check throttle, dedup & chronos page guard`, () => {
    test("aba na /blocked?...url=X ou breath.html não faz fetch de /api/check?url=X em 10 s simulados", async () => {
      const sb = loadBackgroundSandbox(browserKind);
      await sb.context.storageHydrated;
      sb.apiCheckCalls.length = 0;

      const originalUrl = "https://x.com/home";
      sb.tabsById.set(1, {
        id: 1,
        active: true,
        url: `http://127.0.0.1:4545/blocked?entity=x&url=${encodeURIComponent(originalUrl)}`,
      });

      for (let i = 0; i < 7; i++) {
        await sb.dispatchCheckUrl(1, originalUrl, "X", true);
        sb.context.checkServerNavigation(1, originalUrl, "onUpdated");
        sb.advanceTime(1500);
        await flush(5);
      }

      assert.equal(sb.apiCheckCalls.length, 0);

      sb.tabsById.set(2, {
        id: 2,
        active: true,
        url: `${sb.extOrigin}/breath.html?entity=x&url=${encodeURIComponent(originalUrl)}`,
      });
      await sb.dispatchCheckUrl(2, originalUrl, "X", true);
      sb.context.checkServerNavigation(2, originalUrl, "onUpdated");
      await flush(10);

      assert.equal(sb.apiCheckCalls.length, 0);
    });

    test("r4b: onBeforeNavigate saindo da /blocked (sem pendingUrl) checa Y e X; não-navegação de X continua pulada", async () => {
      const sb = loadBackgroundSandbox(browserKind);
      await sb.context.storageHydrated;
      sb.apiCheckCalls.length = 0;

      const urlX = "https://x.com/home";
      const urlY = "https://y.com/page";
      sb.tabsById.set(3, {
        id: 3,
        active: true,
        url: `http://127.0.0.1:4545/blocked?entity=x&url=${encodeURIComponent(urlX)}`,
      });

      // 1. onBeforeNavigate para Y (sem pendingUrl) -> 1 fetch de /api/check?url=Y
      await sb.context.checkServerNavigation(3, urlY, "onBeforeNavigate");
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 1);
      assert.ok(sb.apiCheckCalls[0].includes(encodeURIComponent(urlY)));

      // 2. Mesma aba, onBeforeNavigate para X (reabrir o mesmo site) -> 1 fetch
      await sb.context.checkServerNavigation(3, urlX, "onBeforeNavigate");
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 2);
      assert.ok(sb.apiCheckCalls[1].includes(encodeURIComponent(urlX)));

      // 3. Mesma aba, checagem não-navegação (content_check_url / onUpdated) de X -> 0 fetch adicional
      await sb.dispatchCheckUrl(3, urlX, "X", true);
      await sb.context.checkServerNavigation(3, urlX, "onUpdated");
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 2);

      // Checagem não-navegação de outra URL Y enquanto aba ainda está na /blocked?url=X -> checa normal
      sb.advanceTime(2500);
      await sb.context.checkServerNavigation(3, urlY, "onUpdated");
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 3);
    });

    test("5 pedidos simultâneos da mesma (aba, URL) fazem apenas 1 fetch e compartilham o resultado", async () => {
      const sb = loadBackgroundSandbox(browserKind);
      await sb.context.storageHydrated;
      sb.apiCheckCalls.length = 0;

      sb.tabsById.set(10, {
        id: 10,
        active: true,
        url: "https://example.com/feed",
      });

      let resolveFetch;
      const deferred = new Promise((res) => {
        resolveFetch = res;
      });
      sb.setCheckFetchHandler(() => deferred);

      const p1 = sb.context.checkServerNavigation(10, "https://example.com/feed", "onBeforeNavigate");
      const p2 = sb.context.checkServerNavigation(10, "https://example.com/feed", "onUpdated");
      const p3 = sb.context.checkServerNavigation(10, "https://example.com/feed", "nav");
      const p4 = sb.dispatchCheckUrl(10, "https://example.com/feed", "Example", true);
      const p5 = sb.dispatchCheckUrl(10, "https://example.com/feed", "Example", true);

      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 1);

      resolveFetch({
        ok: true,
        status: 200,
        json: async () => ({
          blocked: true,
          entityId: "g1",
          targetType: "GROUP",
          displayName: "Social",
        }),
      });

      await Promise.all([p1, p2, p3, p4, p5]);
      await flush(10);

      assert.equal(sb.apiCheckCalls.length, 1);
      assert.equal(sb.tabUpdates.length, 1);
      assert.ok(sb.tabUpdates[0].url.includes("/blocked?"));
    });

    test("content_check_url de aba inativa não faz fetch; ativa faz no máximo 1 a cada 5 s", async () => {
      const sb = loadBackgroundSandbox(browserKind);
      await sb.context.storageHydrated;
      sb.apiCheckCalls.length = 0;

      // Aba inativa
      sb.tabsById.set(20, {
        id: 20,
        active: false,
        url: "https://inactive.example/page",
      });
      await sb.dispatchCheckUrl(20, "https://inactive.example/page", "Inactive", false);
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 0);

      // Aba ativa
      sb.tabsById.set(21, {
        id: 21,
        active: true,
        url: "https://active.example/page",
      });
      await sb.dispatchCheckUrl(21, "https://active.example/page", "Active", true);
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 1);

      sb.advanceTime(1500);
      await sb.dispatchCheckUrl(21, "https://active.example/page", "Active", true);
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 1);

      sb.advanceTime(3000);
      await sb.dispatchCheckUrl(21, "https://active.example/page", "Active", true);
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 1);

      sb.advanceTime(1000); // total 5500ms >= 5000ms
      await sb.dispatchCheckUrl(21, "https://active.example/page", "Active", true);
      await flush(10);
      assert.equal(sb.apiCheckCalls.length, 2);
    });
  });
}
