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
    extOrigin,
    setTab: (tab) => tabsById.set(tab.id, tab),
    getTabUpdates: () => tabUpdates,
    clearTabUpdates: () => {
      tabUpdates.length = 0;
    },
    getStorageData: () => storageData,
  };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`Extensão (${browserKind}) — applyServerVerdict (BP-LAT)`, () => {
    test("veredito blocked:true de regra (GROUP/SITE) sem cache redireciona na hora para /blocked e atualiza cache", async () => {
      const { context, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      const targetUrl = "https://example.com/page";
      setTab({ id: 42, url: targetUrl });

      await context.applyServerVerdict(42, targetUrl, {
        blocked: true,
        entityId: "g1",
        displayName: "Multi",
        targetType: "GROUP",
        remainingSeconds: 0,
      });

      const updates = getTabUpdates();
      assert.equal(updates.length, 1, "tabs.update deve ser chamado 1 vez");
      assert.equal(updates[0].tabId, 42);
      const parsed = new URL(updates[0].url);
      assert.equal(parsed.pathname, "/blocked");
      assert.equal(parsed.searchParams.get("entity"), "g1");
      assert.equal(parsed.searchParams.get("site"), "example.com");
      assert.equal(parsed.searchParams.get("rule"), "Multi");
      assert.equal(parsed.searchParams.get("url"), targetUrl);

      // Cache deve estar atualizado para a próxima navegação sair pelo caminho rápido.
      const cachedMatch = context.matchBlockedRule(targetUrl, "");
      assert.ok(cachedMatch, "matchBlockedRule deve encontrar a regra no cache após veredito");
      assert.equal(cachedMatch.entityId, "g1");
    });

    test("veredito ADULT continua redirecionando para /blocked?entity=adult_filter (regressão)", async () => {
      const { context, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      const targetUrl = "https://adult.example.com/";
      setTab({ id: 43, url: targetUrl });

      await context.applyServerVerdict(43, targetUrl, {
        blocked: true,
        targetType: "ADULT",
        reason: "Conteúdo adulto bloqueado",
      });

      const updates = getTabUpdates();
      assert.equal(updates.length, 1);
      const parsed = new URL(updates[0].url);
      assert.equal(parsed.pathname, "/blocked");
      assert.equal(parsed.searchParams.get("entity"), "adult_filter");
      assert.equal(parsed.searchParams.get("site"), "adult.example.com");
      assert.equal(parsed.searchParams.get("url"), targetUrl);
    });

    test("blocked:false, whitelisted:true, URL do Chronos e breath.html não redirecionam", async () => {
      const { context, extOrigin, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      setTab({ id: 44, url: "https://example.org/" });
      await context.applyServerVerdict(44, "https://example.org/", { blocked: false });
      await context.applyServerVerdict(44, "https://example.org/", {
        blocked: true,
        whitelisted: true,
        entityId: "g1",
      });

      setTab({ id: 45, url: "http://127.0.0.1:4545/blocked?entity=g1" });
      await context.applyServerVerdict(45, "http://127.0.0.1:4545/blocked?entity=g1", {
        blocked: true,
        entityId: "g1",
        targetType: "GROUP",
      });

      const breathUrl = `${extOrigin}/breath.html?entity=yt&secs=5`;
      setTab({ id: 46, url: breathUrl });
      await context.applyServerVerdict(46, breathUrl, {
        blocked: true,
        requiresBreath: true,
        entityId: "yt",
        breathSeconds: 5,
      });

      assert.equal(getTabUpdates().length, 0);
    });

    test("corrida: se a aba já navegou para outra URL quando a resposta chega, não redireciona", async () => {
      const { context, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      // Aba estava em example.com, mas usuário já navegou para wikipedia.org
      setTab({ id: 47, url: "https://pt.wikipedia.org/wiki/Chronos" });

      await context.applyServerVerdict(47, "https://example.com/", {
        blocked: true,
        entityId: "g1",
        displayName: "Multi",
        targetType: "GROUP",
      });

      assert.equal(getTabUpdates().length, 0, "não deve redirecionar aba que já mudou de URL");
    });

    test("requiresBreath:true redireciona para página de respiração breath.html, não /blocked", async () => {
      const { context, extOrigin, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      const targetUrl = "https://www.youtube.com/watch?v=123";
      setTab({ id: 48, url: targetUrl });

      await context.applyServerVerdict(48, targetUrl, {
        blocked: false,
        requiresBreath: true,
        entityId: "yt",
        displayName: "YouTube",
        breathSeconds: 7,
      });

      const updates = getTabUpdates();
      assert.equal(updates.length, 1);
      assert.ok(updates[0].url.startsWith(`${extOrigin}/breath.html`), "deve abrir breath.html");
      const parsed = new URL(updates[0].url);
      assert.equal(parsed.searchParams.get("entity"), "yt");
      assert.equal(parsed.searchParams.get("secs"), "7");
      assert.equal(parsed.searchParams.get("url"), targetUrl);
    });

    test("pendingUrl: aba ainda navegando (url=about:blank, pendingUrl=alvo) redireciona normalmente", async () => {
      const { context, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      const targetUrl = "https://example.com/";
      setTab({ id: 49, url: "about:blank", pendingUrl: targetUrl });

      await context.applyServerVerdict(49, targetUrl, {
        blocked: true,
        entityId: "g2",
        displayName: "Parental Win",
        targetType: "GROUP",
      });

      const updates = getTabUpdates();
      assert.equal(updates.length, 1);
      const parsed = new URL(updates[0].url);
      assert.equal(parsed.pathname, "/blocked");
      assert.equal(parsed.searchParams.get("entity"), "g2");
    });

    test("corrida em ADULT e requiresBreath também respeita mudança de URL da aba", async () => {
      const { context, setTab, getTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      setTab({ id: 50, url: "https://safe.example.com/" });
      await context.applyServerVerdict(50, "https://adult.example.com/", {
        blocked: true,
        targetType: "ADULT",
        reason: "Conteúdo adulto bloqueado",
      });
      await context.applyServerVerdict(50, "https://www.youtube.com/watch?v=1", {
        blocked: false,
        requiresBreath: true,
        entityId: "yt",
        breathSeconds: 5,
      });

      assert.equal(getTabUpdates().length, 0);
    });

    test("BP-FOCUS: veredito com blockReason:'focus' redireciona para /blocked com reason=focus (e sem blockReason mantém sem reason)", async () => {
      const { context, setTab, getTabUpdates, clearTabUpdates } = loadBackgroundSandbox(browserKind);
      await new Promise((r) => setTimeout(r, 0));

      const focusUrl = "https://www.reddit.com/r/rust";
      setTab({ id: 51, url: focusUrl });

      await context.applyServerVerdict(51, focusUrl, {
        blocked: true,
        entityId: "reddit",
        displayName: "Reddit",
        targetType: "SITE",
        remainingSeconds: 6600,
        blockReason: "focus",
        focusEndsAt: 1800000000,
      });

      let updates = getTabUpdates();
      assert.equal(updates.length, 1);
      let parsed = new URL(updates[0].url);
      assert.equal(parsed.pathname, "/blocked");
      assert.equal(parsed.searchParams.get("reason"), "focus");

      clearTabUpdates();
      const quotaUrl = "https://example.org/page";
      setTab({ id: 52, url: quotaUrl });

      await context.applyServerVerdict(52, quotaUrl, {
        blocked: true,
        entityId: "ex",
        displayName: "Example",
        targetType: "SITE",
        remainingSeconds: 0,
      });

      updates = getTabUpdates();
      assert.equal(updates.length, 1);
      parsed = new URL(updates[0].url);
      assert.equal(parsed.pathname, "/blocked");
      assert.equal(parsed.searchParams.get("reason"), null);
    });
  });
}
