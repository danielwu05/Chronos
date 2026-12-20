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

  let activeTabs = [];
  const fetchedUrls = [];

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
        if (typeof cb === "function") cb(activeTabs);
        return Promise.resolve(activeTabs);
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
      return {
        ok: true,
        status: 200,
        json: async () => ({}),
      };
    },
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
    // Firefox MV2 loads focus_filters_core.js via manifest scripts antes do background.js
    const coreCode = fs.readFileSync(path.join(extDir, "focus_filters_core.js"), "utf8");
    vm.runInContext(coreCode, context, { filename: "focus_filters_core.js" });
  }

  const bgCode = fs.readFileSync(path.join(extDir, "background.js"), "utf8");
  vm.runInContext(bgCode, context, { filename: "background.js" });

  return {
    context,
    extOrigin,
    setActiveTabs: (tabs) => {
      activeTabs = tabs;
    },
    getFetchedUrls: () => fetchedUrls,
    clearFetchedUrls: () => {
      fetchedUrls.length = 0;
    },
  };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`Extensão (${browserKind}) — verificação exata de URLs locais e breath.html`, () => {
    test("isChronosLocalUrl rejeita URLs externas com ?x=127.0.0.1:4545, porta diferente ou subdomínio falso", () => {
      const { context } = loadBackgroundSandbox(browserKind);

      assert.equal(context.isChronosLocalUrl("https://reddit.com/?x=127.0.0.1:4545"), false);
      assert.equal(context.isChronosLocalUrl("http://www.sexooops.com/?x=127.0.0.1:5545"), false);
      assert.equal(context.isChronosLocalUrl("http://127.0.0.1:45450/"), false);
      assert.equal(context.isChronosLocalUrl("http://127.0.0.1:4545.evil.com/"), false);

      assert.equal(context.isChronosLocalUrl("http://127.0.0.1:4545/"), true);
      assert.equal(context.isChronosLocalUrl("http://127.0.0.1:5545/blocked"), true);
    });

    test("isChronosBlockedPageUrl exige origin exato do Chronos e pathname === /blocked", () => {
      const { context } = loadBackgroundSandbox(browserKind);

      assert.equal(context.isChronosBlockedPageUrl("https://a.com/#127.0.0.1:5545/blocked"), false);
      assert.equal(context.isChronosBlockedPageUrl("http://127.0.0.1:4545/blocked?x"), true);
      assert.equal(context.isChronosBlockedPageUrl("http://127.0.0.1:5545/blocked"), true);
      assert.equal(context.isChronosBlockedPageUrl("http://127.0.0.1:4545/other"), false);
    });

    test("isExtensionBreathUrl aceita apenas a URL real de breath.html da extensão", () => {
      const { context, extOrigin } = loadBackgroundSandbox(browserKind);

      assert.equal(context.isExtensionBreathUrl("https://yt.com/#breath.html?entity=x"), false);
      assert.equal(
        context.isExtensionBreathUrl(`${extOrigin}/breath.html?entity=youtube&secs=5`),
        true
      );
    });

    test("funções de URL tratam string vazia e URL inválida como false", () => {
      const { context } = loadBackgroundSandbox(browserKind);

      for (const bad of ["", null, undefined, "not-a-url", "://broken"]) {
        assert.equal(context.isChronosLocalUrl(bad), false);
        assert.equal(context.isChronosBlockedPageUrl(bad), false);
        assert.equal(context.isExtensionBreathUrl(bad), false);
      }
    });

    test("syncWithChronos envia activeUrl para URL externa com ?x=127.0.0.1:4545 e omite para página do Chronos", async () => {
      const { context, setActiveTabs, getFetchedUrls, clearFetchedUrls } =
        loadBackgroundSandbox(browserKind);

      // Aguarda o syncWithChronos disparado na hidratação inicial terminar.
      await new Promise((r) => setTimeout(r, 0));

      clearFetchedUrls();
      setActiveTabs([
        {
          id: 10,
          windowId: 1,
          active: true,
          audible: false,
          url: "https://reddit.com/?x=127.0.0.1:4545",
          title: "Reddit",
        },
      ]);
      await context.syncWithChronos();
      const statusCallExternal = getFetchedUrls().find((u) => u.includes("/api/status"));
      assert.ok(statusCallExternal, "deve chamar /api/status");
      const parsedExternal = new URL(statusCallExternal);
      assert.equal(
        parsedExternal.searchParams.get("activeUrl"),
        "https://reddit.com/?x=127.0.0.1:4545"
      );

      clearFetchedUrls();
      setActiveTabs([
        {
          id: 11,
          windowId: 1,
          active: true,
          audible: false,
          url: "http://127.0.0.1:4545/blocked?x",
          title: "Blocked",
        },
      ]);
      await context.syncWithChronos();
      const statusCallLocal = getFetchedUrls().find((u) => u.includes("/api/status"));
      assert.ok(statusCallLocal, "deve chamar /api/status");
      const parsedLocal = new URL(statusCallLocal);
      assert.equal(parsedLocal.searchParams.get("activeUrl"), null);
    });
  });
}
