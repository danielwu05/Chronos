const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function loadSyncSandbox(browserKind, initialDelayMs = 10) {
  const isFirefox = browserKind === "firefox";
  const extDir = path.resolve(
    __dirname,
    isFirefox ? "../../chronos_extension_firefox" : "../../chronos_extension"
  );
  const extOrigin = isFirefox
    ? "moz-extension://chronos-test-id"
    : "chrome-extension://chronos-test-id";

  let nowMs = 100000;
  let nextTimerId = 1;
  const timers = new Map();

  const FakeDate = class extends Date {
    constructor(...args) {
      if (args.length === 0) super(nowMs);
      else super(...args);
    }
    static now() {
      return nowMs;
    }
  };

  function vSetTimeout(fn, ms = 0, ...args) {
    const id = nextTimerId++;
    const delay = Math.max(0, Number(ms) || 0);
    timers.set(id, {
      id,
      fn,
      args,
      runAt: nowMs + delay,
      intervalMs: null,
    });
    return id;
  }

  function vClearTimeout(id) {
    timers.delete(id);
  }

  function vSetInterval(fn, ms = 0, ...args) {
    const id = nextTimerId++;
    const intervalMs = Math.max(1, Number(ms) || 1);
    timers.set(id, {
      id,
      fn,
      args,
      runAt: nowMs + intervalMs,
      intervalMs,
    });
    return id;
  }

  function vClearInterval(id) {
    timers.delete(id);
  }

  async function flushMicrotasks() {
    for (let i = 0; i < 15; i++) {
      await Promise.resolve();
    }
  }

  async function advanceBy(ms) {
    const target = nowMs + ms;
    while (true) {
      let earliest = null;
      for (const t of timers.values()) {
        if (t.runAt <= target && (!earliest || t.runAt < earliest.runAt)) {
          earliest = t;
        }
      }
      if (!earliest) break;
      nowMs = earliest.runAt;
      if (earliest.intervalMs !== null) {
        earliest.runAt = nowMs + earliest.intervalMs;
      } else {
        timers.delete(earliest.id);
      }
      if (typeof earliest.fn === "function") {
        earliest.fn(...earliest.args);
      }
      await flushMicrotasks();
    }
    nowMs = target;
    await flushMicrotasks();
  }

  let statusDelayMs = initialDelayMs;
  let inFlight = 0;
  let maxInFlight = 0;
  let totalStatusRequests = 0;
  let abortedStatusRequests = 0;
  const statusStartTimes = [];

  const tabActivatedListeners = [];
  const tabUpdatedListeners = [];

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
        const list = [{ id: 1, url: "https://example.com", title: "Example", active: true }];
        if (typeof cb === "function") cb(list);
        return Promise.resolve(list);
      },
      get: (_tabId, cb) => {
        const tab = { id: 1, url: "https://example.com", title: "Example", active: true };
        if (typeof cb === "function") cb(tab);
        return Promise.resolve(tab);
      },
      update: (tabId, props) => Promise.resolve({ id: tabId, ...props }),
      onUpdated: {
        addListener: (fn) => {
          if (typeof fn === "function") tabUpdatedListeners.push(fn);
        },
      },
      onActivated: {
        addListener: (fn) => {
          if (typeof fn === "function") tabActivatedListeners.push(fn);
        },
      },
      onRemoved: { addListener: () => {} },
    },
    windows: {
      getLastFocused: (_opts, cb) => {
        const win = { id: 1, focused: true };
        if (typeof cb === "function") cb(win);
        return Promise.resolve(win);
      },
      onRemoved: { addListener: () => {} },
      onFocusChanged: { addListener: () => {} },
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
    setTimeout: vSetTimeout,
    clearTimeout: vClearTimeout,
    setInterval: vSetInterval,
    clearInterval: vClearInterval,
    importScripts: (...files) => {
      for (const file of files) {
        const code = fs.readFileSync(path.join(extDir, file), "utf8");
        vm.runInContext(code, context, { filename: file });
      }
    },
    fetch: (url, opts = {}) => {
      const u = String(url);
      if (u.includes("/api/status")) {
        totalStatusRequests += 1;
        statusStartTimes.push(nowMs);
        inFlight += 1;
        if (inFlight > maxInFlight) maxInFlight = inFlight;

        return new Promise((resolve, reject) => {
          let settled = false;
          const finish = (fn) => {
            if (settled) return;
            settled = true;
            inFlight -= 1;
            fn();
          };

          const delayTimer = vSetTimeout(() => {
            finish(() =>
              resolve({
                ok: true,
                status: 200,
                json: async () => ({
                  sites: [],
                  focusFilters: {},
                  adultFilter: {},
                  port: 4545,
                }),
              })
            );
          }, statusDelayMs);

          if (opts.signal) {
            if (opts.signal.aborted) {
              vClearTimeout(delayTimer);
              abortedStatusRequests += 1;
              const err = new Error("Aborted");
              err.name = "AbortError";
              finish(() => reject(err));
              return;
            }
            opts.signal.addEventListener(
              "abort",
              () => {
                vClearTimeout(delayTimer);
                abortedStatusRequests += 1;
                const err = new Error("Aborted");
                err.name = "AbortError";
                finish(() => reject(err));
              },
              { once: true }
            );
          }
        });
      }
      if (u.includes("/api/events")) {
        return new Promise((_resolve, reject) => {
          if (opts.signal) {
            opts.signal.addEventListener(
              "abort",
              () => reject(new Error("Aborted")),
              { once: true }
            );
          }
        });
      }
      return Promise.resolve({ ok: true, status: 200, json: async () => ({}) });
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

  return {
    context,
    flushMicrotasks,
    advanceBy,
    setStatusDelayMs: (ms) => {
      statusDelayMs = ms;
    },
    triggerTabActivated: () => {
      for (const fn of tabActivatedListeners) {
        fn({ tabId: 1, windowId: 1 });
      }
    },
    stats: () => ({
      inFlight,
      maxInFlight,
      totalStatusRequests,
      abortedStatusRequests,
      statusStartTimes: [...statusStartTimes],
      nowMs,
    }),
    resetStats: () => {
      maxInFlight = inFlight;
      totalStatusRequests = 0;
      abortedStatusRequests = 0;
      statusStartTimes.length = 0;
    },
  };
}

for (const browserKind of ["chrome", "firefox"]) {
  describe(`syncWithChronos single-flight & adaptive backoff (${browserKind})`, () => {
    test("1. slow 4s server in 10s simulated: max 1 open at a time and <= 4 requests", async () => {
      const sb = loadSyncSandbox(browserKind, 4000);
      await sb.flushMicrotasks();
      await sb.advanceBy(10000);

      const s = sb.stats();
      assert.equal(s.maxInFlight, 1, `expected maxInFlight === 1, got ${s.maxInFlight}`);
      assert.ok(
        s.totalStatusRequests <= 4,
        `expected <= 4 requests in 10s, got ${s.totalStatusRequests}`
      );
      assert.equal(
        s.abortedStatusRequests,
        0,
        `expected 0 aborted requests (5s timeout > 4s server), got ${s.abortedStatusRequests}`
      );
    });

    test("2. 5 tab events while /api/status is open: only 1 extra request after current finishes", async () => {
      const sb = loadSyncSandbox(browserKind, 2000);
      await sb.flushMicrotasks();

      const before = sb.stats();
      assert.equal(before.totalStatusRequests, 1);
      assert.equal(before.inFlight, 1);

      await sb.advanceBy(200);
      for (let i = 0; i < 5; i++) {
        sb.triggerTabActivated();
      }
      await sb.flushMicrotasks();

      // Still only 1 in-flight during the 2s request
      assert.equal(sb.stats().maxInFlight, 1);
      assert.equal(sb.stats().totalStatusRequests, 1);

      // Advance past 2000ms (first finishes at +1800ms), second runs for 2000ms
      await sb.advanceBy(1850);
      assert.equal(sb.stats().totalStatusRequests, 2);
      assert.equal(sb.stats().maxInFlight, 1);

      // Advance another 2100ms so the single extra request completes, no 3rd queued
      await sb.advanceBy(2100);
      assert.equal(sb.stats().totalStatusRequests, 2);
    });

    test("3. fast 10ms server: maintains ~1.5s cadence", async () => {
      const sb = loadSyncSandbox(browserKind, 10);
      await sb.flushMicrotasks();
      await sb.advanceBy(6200);

      const s = sb.stats();
      assert.equal(s.maxInFlight, 1);
      // t=0, ~1510, ~3020, ~4530, ~6040 -> 5 requests in 6.2s
      assert.ok(
        s.totalStatusRequests >= 4 && s.totalStatusRequests <= 5,
        `expected 4..5 requests in 6.2s at 1.5s cadence, got ${s.totalStatusRequests}`
      );
    });

    test("4. 2s response -> next interval 3s; then 10ms response -> resets to 1.5s", async () => {
      const sb = loadSyncSandbox(browserKind, 2000);
      await sb.flushMicrotasks();

      // Request 1 starts at t=0, finishes at t=2000ms (> 1500ms -> backoff to 3000ms)
      await sb.advanceBy(2050);
      assert.equal(sb.stats().totalStatusRequests, 1);

      // After 2000ms more (t=4050ms, 2050ms since finish), still waiting for 3000ms interval
      await sb.advanceBy(2000);
      assert.equal(
        sb.stats().totalStatusRequests,
        1,
        "should not fire before 3s backoff elapsed"
      );

      // Switch server to fast 10ms before next tick fires at t=5000ms
      sb.setStatusDelayMs(10);
      await sb.advanceBy(1050); // t=5100ms: request 2 fires at 5000ms and finishes in 10ms
      assert.equal(sb.stats().totalStatusRequests, 2);

      // Fast response (10ms) resets interval to 1500ms -> request 3 fires at ~6510ms
      await sb.advanceBy(1550); // t=6650ms
      assert.equal(
        sb.stats().totalStatusRequests,
        3,
        "should reset interval to 1.5s after fast 10ms response"
      );
    });
  });
}
