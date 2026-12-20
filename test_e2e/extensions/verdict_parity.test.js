const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const CASES_PATH = path.resolve(__dirname, "fixtures/verdict_cases.json");
const TABLE = JSON.parse(fs.readFileSync(CASES_PATH, "utf8"));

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
    setTab: (tab) => tabsById.set(tab.id, tab),
    getTabUpdates: () => tabUpdates,
  };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`Paridade tabela única (${browserKind}) — verdict_cases.json`, () => {
    for (const c of TABLE.cases) {
      test(`${c.id}: ${c.title}`, async () => {
        const { context, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
        await new Promise((r) => setTimeout(r, 0));

        setTab({ id: 100, url: c.request.url });
        const verdictPayload = {
          displayName: (c.rules && c.rules[0] && c.rules[0].displayName) || "Chronos",
          targetType: c.expected.apiCheck.targetType || "SITE",
          ...c.expected.apiCheck,
        };
        if (typeof verdictPayload.breathGraceOffsetSeconds === "number") {
          verdictPayload.breathGraceUntil =
            Math.floor(Date.now() / 1000) + verdictPayload.breathGraceOffsetSeconds;
          delete verdictPayload.breathGraceOffsetSeconds;
        }
        await context.applyServerVerdict(100, c.request.url, verdictPayload);

        const updates = getTabUpdates();
        if (c.expected.extension.action === "allow") {
          assert.equal(updates.length, 0, `${c.id}: não deve redirecionar`);
        } else if (c.expected.extension.action === "redirect_blocked") {
          assert.equal(updates.length, 1, `${c.id}: deve redirecionar 1 vez`);
          const parsed = new URL(updates[0].url);
          assert.equal(parsed.pathname, "/blocked");
          assert.equal(parsed.searchParams.get("entity"), c.expected.extension.entityParam);
          if (c.expected.extension.reasonParam) {
            assert.equal(parsed.searchParams.get("reason"), c.expected.extension.reasonParam);
          }
        } else if (c.expected.extension.action === "redirect_breath") {
          assert.equal(updates.length, 1, `${c.id}: deve redirecionar para breath.html`);
          const parsed = new URL(updates[0].url);
          assert.equal(parsed.pathname, "/breath.html");
          assert.equal(parsed.searchParams.get("entity"), c.expected.extension.entityParam);
        } else if (c.expected.extension.action === "redirect_url") {
          assert.equal(updates.length, 1, `${c.id}: deve redirecionar para URL`);
          assert.equal(updates[0].url, c.expected.extension.targetUrl);
        } else {
          assert.fail(`Ação de extensão não suportada no harness: ${c.expected.extension.action}`);
        }
      });
    }
  });
}
