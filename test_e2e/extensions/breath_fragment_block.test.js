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
  const listeners = {
    onBeforeNavigate: [],
    onHistoryStateUpdated: [],
    onUpdated: [],
  };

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
        if (typeof cb === "function") cb({ ...tab });
        return Promise.resolve({ ...tab });
      },
      update: (tabId, updateProperties) => {
        tabUpdates.push({ tabId, ...updateProperties });
        const existing = tabsById.get(tabId) || { id: tabId, active: true, title: "" };
        const next = { ...existing, ...updateProperties };
        tabsById.set(tabId, next);
        return Promise.resolve(next);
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
    setInterval: (fn, ms, ...args) => {
      const t = setInterval(fn, ms, ...args);
      if (t && typeof t.unref === "function") t.unref();
      return t;
    },
    clearInterval,
    importScripts: (...scripts) => {
      for (const s of scripts) {
        const scriptPath = path.join(extDir, s);
        vm.runInContext(fs.readFileSync(scriptPath, "utf8"), context, {
          filename: scriptPath,
        });
      }
    },
    fetch: async (url) => {
      const u = String(url);
      if (u.includes("/api/check")) {
        return {
          ok: true,
          status: 200,
          json: async () => ({
            blocked: true,
            whitelisted: false,
            requiresBreath: false,
            entityId: "reddit",
            displayName: "Reddit",
          }),
        };
      }
      if (u.includes("/api/status")) {
        return {
          ok: true,
          status: 200,
          json: async () => ({
            sites: [
              {
                entityId: "reddit",
                displayName: "Reddit",
                patterns: ["reddit.com"],
                isBlocked: true,
                remainingSeconds: 0,
              },
            ],
            antiCheatActive: false,
            focusFilters: {},
          }),
        };
      }
      return { ok: true, status: 200, json: async () => ({}) };
    },
    chrome: chromeMock,
  };
  if (isFirefox) context.browser = chromeMock;
  context.globalThis = context;
  vm.createContext(context);

  const corePath = path.join(extDir, "focus_filters_core.js");
  if (isFirefox && fs.existsSync(corePath)) {
    vm.runInContext(fs.readFileSync(corePath, "utf8"), context, { filename: corePath });
  }
  const bgPath = path.join(extDir, "background.js");
  vm.runInContext(fs.readFileSync(bgPath, "utf8"), context, { filename: bgPath });

  return { context, tabsById, tabUpdates, listeners };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`CA-3-W #breath.html?entity=x on blocked site (${browserKind})`, () => {
    test("navigating to blocked URL with #breath.html?entity=x redirects to /blocked and stays on /blocked", async () => {
      const { context, tabsById, tabUpdates, listeners } = loadBackgroundSandbox(browserKind);
      await context.storageHydrated;
      await context.syncWithChronos();

      const targetUrl = "https://www.reddit.com/#breath.html?entity=x";
      tabsById.set(1, { id: 1, url: targetUrl, active: true, title: "Reddit" });

      assert.equal(context.isExtensionBreathUrl(targetUrl), false);
      assert.ok(context.matchBlockedRule(targetUrl, "Reddit"));

      for (const fn of listeners.onBeforeNavigate) {
        fn({ tabId: 1, frameId: 0, url: targetUrl });
      }
      await new Promise((r) => setTimeout(r, 30));

      const afterNav = tabsById.get(1);
      assert.match(afterNav.url, /^http:\/\/127\.0\.0\.1:(4545|5545)\/blocked\?/);

      // Simulate onUpdated firing for /blocked and repeated poll checks
      for (const fn of listeners.onUpdated) {
        fn(1, { url: afterNav.url }, afterNav);
      }
      context.checkOpenTabsAgainstBlockedRules();
      await new Promise((r) => setTimeout(r, 30));

      assert.match(tabsById.get(1).url, /^http:\/\/127\.0\.0\.1:(4545|5545)\/blocked\?/);
      assert.equal(tabUpdates.length, 1);
    });
  });
}
