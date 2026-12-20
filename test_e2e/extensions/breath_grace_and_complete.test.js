const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function loadBackgroundSandbox(browserKind, { fetchHandler, initialTimeMs } = {}) {
  const isFirefox = browserKind === "firefox";
  const extDir = path.resolve(
    __dirname,
    isFirefox ? "../../chronos_extension_firefox" : "../../chronos_extension"
  );
  const extOrigin = isFirefox
    ? "moz-extension://chronos-test-id"
    : "chrome-extension://chronos-test-id";

  let currentNowMs = initialTimeMs || Date.now();
  const tabUpdates = [];
  const tabsById = new Map();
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

  class FakeDate extends Date {
    constructor(...args) {
      if (args.length === 0) super(currentNowMs);
      else super(...args);
    }
    static now() {
      return currentNowMs;
    }
  }

  const context = {
    console,
    URL,
    URLSearchParams,
    AbortController,
    Date: FakeDate,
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
    importScripts: (...scripts) => {
      for (const s of scripts) {
        const scriptPath = path.join(extDir, s);
        vm.runInContext(fs.readFileSync(scriptPath, "utf8"), context, {
          filename: scriptPath,
        });
      }
    },
    fetch: fetchHandler || (async () => ({ ok: true, status: 200, json: async () => ({}) })),
    chrome: chromeMock,
  };
  if (isFirefox) {
    context.browser = {
      ...chromeMock,
      runtime: { ...runtimeApi, getBrowserInfo: async () => ({ name: "Firefox" }) },
    };
  }
  context.globalThis = context;
  vm.createContext(context);

  const corePath = path.join(extDir, "focus_filters_core.js");
  if (isFirefox && fs.existsSync(corePath)) {
    vm.runInContext(fs.readFileSync(corePath, "utf8"), context, { filename: corePath });
  }
  const bgPath = path.join(extDir, "background.js");
  vm.runInContext(fs.readFileSync(bgPath, "utf8"), context, { filename: bgPath });

  return {
    context,
    extOrigin,
    tabsById,
    tabUpdates,
    listeners,
    setNowMs: (ms) => {
      currentNowMs = ms;
    },
    sendRuntimeMessage: (msg) =>
      new Promise((resolve) => {
        let responded = false;
        const sendResponse = (resp) => {
          if (!responded) {
            responded = true;
            resolve(resp);
          }
        };
        for (const fn of listeners.onMessage) {
          const keepOpen = fn(msg, {}, sendResponse);
          if (!keepOpen && !responded) resolve(undefined);
        }
      }),
  };
}

function loadBreathPageSandbox(browserKind, { sendMessageImpl } = {}) {
  const isFirefox = browserKind === "firefox";
  const extDir = path.resolve(
    __dirname,
    isFirefox ? "../../chronos_extension_firefox" : "../../chronos_extension"
  );

  const elements = new Map();
  function makeEl(id) {
    const el = {
      id,
      textContent: "",
      disabled: false,
      hidden: false,
      listeners: {},
      addEventListener(evt, fn) {
        this.listeners[evt] = this.listeners[evt] || [];
        this.listeners[evt].push(fn);
      },
      click() {
        for (const fn of this.listeners.click || []) fn();
      },
    };
    elements.set(id, el);
    return el;
  }

  for (const id of [
    "breath-badge",
    "breath-countdown",
    "breath-question",
    "breath-subtitle",
    "breath-error",
    "btn-give-up",
    "btn-open",
  ]) {
    makeEl(id);
  }

  const replacedUrls = [];
  let intervalCb = null;

  const runtimeApi = {
    lastError: null,
    sendMessage: sendMessageImpl || ((_msg, cb) => cb && cb({ success: true })),
  };

  const context = {
    console,
    URLSearchParams,
    Math,
    Number,
    String,
    Boolean,
    setInterval: (fn) => {
      intervalCb = fn;
      return 1;
    },
    clearInterval: () => {},
    document: {
      readyState: "complete",
      getElementById: (id) => elements.get(id) || null,
      addEventListener: () => {},
    },
    window: {
      location: {
        search: "?entity=gnu&name=GNU&secs=1&url=https%3A%2F%2Fgnu.org%2F&lang=pt-BR",
        replace: (url) => replacedUrls.push(url),
      },
      history: { length: 1, back: () => {} },
      close: () => {},
    },
    chrome: { runtime: runtimeApi },
  };
  context.globalThis = context;
  vm.createContext(context);

  const breathCode = fs.readFileSync(path.join(extDir, "breath.js"), "utf8");
  vm.runInContext(breathCode, context, { filename: "breath.js" });

  return {
    elements,
    replacedUrls,
    runtimeApi,
    tickSecond: () => {
      if (intervalCb) intervalCb();
    },
  };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`BREATH-W1 (${browserKind})`, () => {
    test("1. Cache com breathGraceUntil vencido -> matchBreathRule devolve a regra", async () => {
      const baseMs = 1_700_000_000_000;
      const baseSec = Math.floor(baseMs / 1000);
      const { context, setNowMs, sendRuntimeMessage } = loadBackgroundSandbox(browserKind, {
        initialTimeMs: baseMs,
        fetchHandler: async (url) => {
          const u = String(url);
          if (u.includes("/api/status")) {
            return {
              ok: true,
              status: 200,
              json: async () => ({
                sites: [
                  {
                    entityId: "gnu",
                    displayName: "GNU",
                    pattern: "gnu.org",
                    isBlocked: false,
                    remainingSeconds: 600,
                    breathSeconds: 10,
                    requiresBreath: true,
                    breathGraceUntil: null,
                  },
                ],
                antiCheatActive: false,
                focusFilters: {},
              }),
            };
          }
          if (u.includes("/api/breath/complete")) {
            return {
              ok: true,
              status: 200,
              json: async () => ({ success: true, graceUntil: baseSec + 600 }),
            };
          }
          return { ok: true, status: 200, json: async () => ({}) };
        },
      });

      await context.storageHydrated;
      await context.syncWithChronos();

      assert.ok(context.matchBreathRule("https://gnu.org/", "GNU"));

      const resp = await sendRuntimeMessage({
        type: "CHRONOS_BREATH_COMPLETE",
        entityId: "gnu",
        entity: "https://gnu.org/",
      });
      assert.equal(resp.success, true);

      // Durante a tolerância, não pede respiro
      assert.equal(context.matchBreathRule("https://gnu.org/", "GNU"), null);

      // Após a tolerância expirar (sem recarregar /api/status), matchBreathRule DEVE devolver a regra
      setNowMs((baseSec + 601) * 1000);
      const expiredMatch = context.matchBreathRule("https://gnu.org/", "GNU");
      assert.ok(expiredMatch, "matchBreathRule deve voltar a pedir respiro após expirar breathGraceUntil");
      assert.equal(expiredMatch.entityId, "gnu");
    });

    test("2. complete com sucesso -> mesma URL e outra aba da regra NÃO redirecionam durante tolerância", async () => {
      const baseMs = 1_700_000_000_000;
      const baseSec = Math.floor(baseMs / 1000);
      const { context, tabsById, tabUpdates, listeners, sendRuntimeMessage } =
        loadBackgroundSandbox(browserKind, {
          initialTimeMs: baseMs,
          fetchHandler: async (url) => {
            const u = String(url);
            if (u.includes("/api/status")) {
              return {
                ok: true,
                status: 200,
                json: async () => ({
                  sites: [
                    {
                      entityId: "gnu",
                      displayName: "GNU",
                      patterns: ["gnu.org"],
                      isBlocked: false,
                      remainingSeconds: 600,
                      breathSeconds: 10,
                      requiresBreath: true,
                      breathGraceUntil: null,
                    },
                  ],
                  antiCheatActive: false,
                  focusFilters: {},
                }),
              };
            }
            if (u.includes("/api/breath/complete")) {
              return {
                ok: true,
                status: 200,
                json: async () => ({ success: true, graceUntil: baseSec + 600 }),
              };
            }
            if (u.includes("/api/check")) {
              return {
                ok: true,
                status: 200,
                json: async () => ({
                  blocked: false,
                  requiresBreath: true,
                  breathSeconds: 10,
                  breathGraceUntil: baseSec + 600,
                  entityId: "gnu",
                  displayName: "GNU",
                }),
              };
            }
            return { ok: true, status: 200, json: async () => ({}) };
          },
        });

      await context.storageHydrated;
      await context.syncWithChronos();

      const resp = await sendRuntimeMessage({
        type: "CHRONOS_BREATH_COMPLETE",
        entityId: "gnu",
        entity: "https://gnu.org/",
      });
      assert.equal(resp.success, true);

      tabsById.set(1, { id: 1, url: "https://gnu.org/", active: true, title: "GNU" });
      tabsById.set(2, { id: 2, url: "https://www.gnu.org/software/", active: false, title: "GNU" });

      for (const fn of listeners.onBeforeNavigate) {
        fn({ tabId: 1, frameId: 0, url: "https://gnu.org/" });
        fn({ tabId: 2, frameId: 0, url: "https://www.gnu.org/software/" });
      }
      await new Promise((r) => setTimeout(r, 30));

      assert.equal(tabUpdates.length, 0);
    });

    test("3. complete falha -> breath.js não navega e mantém botão habilitado", () => {
      const { elements, replacedUrls, tickSecond } = loadBreathPageSandbox(browserKind, {
        sendMessageImpl: (_msg, cb) => {
          cb({ success: false, message: "Falha no servidor" });
        },
      });

      tickSecond(); // 1s -> 0s
      const openBtn = elements.get("btn-open");
      assert.equal(openBtn.disabled, false);

      openBtn.click();

      assert.equal(replacedUrls.length, 0, "não deve navegar quando complete falha");
      assert.equal(openBtn.disabled, false, "deve manter o botão Abrir habilitado após falha");
      assert.match(elements.get("breath-error").textContent, /Falha no servidor/);
    });

    test("3b. complete com sucesso -> breath.js navega para state.url", () => {
      const { elements, replacedUrls, tickSecond } = loadBreathPageSandbox(browserKind, {
        sendMessageImpl: (_msg, cb) => {
          cb({ success: true, graceUntil: 1700000600 });
        },
      });

      tickSecond();
      elements.get("btn-open").click();

      assert.deepEqual(replacedUrls, ["https://gnu.org/"]);
    });

    test("4. Veredito do servidor requiresBreath:true + breathGraceUntil futuro -> sem redirecionamento", async () => {
      const baseMs = 1_700_000_000_000;
      const baseSec = Math.floor(baseMs / 1000);
      const { context, tabsById, tabUpdates } = loadBackgroundSandbox(browserKind, {
        initialTimeMs: baseMs,
      });
      await new Promise((r) => setTimeout(r, 0));

      const url = "https://gnu.org/";
      tabsById.set(10, { id: 10, url, active: true, title: "GNU" });

      const redirected = await context.applyServerVerdict(10, url, {
        blocked: false,
        requiresBreath: true,
        breathSeconds: 10,
        breathGraceUntil: baseSec + 600,
        entityId: "gnu",
        displayName: "GNU",
      });

      assert.equal(redirected, false);
      assert.equal(tabUpdates.length, 0);
    });

    test("5. Regressão: regra sem respiro / bloqueada continua igual", async () => {
      const baseMs = 1_700_000_000_000;
      const { context, tabsById, tabUpdates } = loadBackgroundSandbox(browserKind, {
        initialTimeMs: baseMs,
        fetchHandler: async (url) => {
          if (String(url).includes("/api/status")) {
            return {
              ok: true,
              status: 200,
              json: async () => ({
                sites: [
                  {
                    entityId: "no-breath",
                    displayName: "NoBreath",
                    pattern: "example.org",
                    isBlocked: false,
                    remainingSeconds: 600,
                    breathSeconds: 0,
                    requiresBreath: false,
                  },
                  {
                    entityId: "blocked-site",
                    displayName: "Blocked",
                    pattern: "reddit.com",
                    isBlocked: true,
                    remainingSeconds: 0,
                    breathSeconds: 10,
                    requiresBreath: true,
                  },
                ],
                antiCheatActive: false,
                focusFilters: {},
              }),
            };
          }
          return { ok: true, status: 200, json: async () => ({}) };
        },
      });

      await context.storageHydrated;
      await context.syncWithChronos();

      assert.equal(context.matchBreathRule("https://example.org/", "Example"), null);
      assert.equal(context.matchBreathRule("https://reddit.com/", "Reddit"), null);
      assert.ok(context.matchBlockedRule("https://reddit.com/", "Reddit"));

      tabsById.set(20, { id: 20, url: "https://reddit.com/", active: true, title: "Reddit" });
      const redirected = await context.applyServerVerdict(20, "https://reddit.com/", {
        blocked: true,
        entityId: "blocked-site",
        displayName: "Blocked",
      });
      assert.equal(redirected, true);
      assert.equal(tabUpdates.length, 1);
      assert.match(tabUpdates[0].url, /\/blocked\?/);
    });
  });
}
