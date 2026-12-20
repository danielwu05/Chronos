const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function loadBackgroundWithSites(browserKind, sites) {
  const isFirefox = browserKind === "firefox";
  const extDir = path.resolve(
    __dirname,
    isFirefox ? "../../chronos_extension_firefox" : "../../chronos_extension"
  );
  const extOrigin = isFirefox
    ? "moz-extension://chronos-test-id"
    : "chrome-extension://chronos-test-id";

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
        if (typeof cb === "function") cb([]);
        return Promise.resolve([]);
      },
      update: () => Promise.resolve(),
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
    alarms: { create: () => {}, clear: () => {}, onAlarm: { addListener: () => {} } },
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
      if (String(url).includes("/api/status")) {
        return {
          ok: true,
          status: 200,
          json: async () => ({ online: true, sites, focusFilters: {} }),
        };
      }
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
  return context;
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`Extensão (${browserKind}) — KEYWORD em query string`, () => {
    test("matchBlockedRule bloqueia https://news.local/a?q=jogos e libera /economia", async () => {
      const ctx = loadBackgroundWithSites(browserKind, [
        {
          entityId: "v_kw",
          displayName: "Jogos KW",
          targetType: "KEYWORD",
          pattern: "jogos",
          isBlocked: true,
          remainingSeconds: 0,
        },
      ]);
      await ctx.syncWithChronos();

      const hit = ctx.matchBlockedRule("https://news.local/a?q=jogos", "");
      assert.equal(hit && hit.entityId, "v_kw");
      assert.equal(ctx.matchBlockedRule("https://news.local/economia", ""), null);
    });
  });
}
