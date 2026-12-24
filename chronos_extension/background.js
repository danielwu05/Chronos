// Chronos Focus Engine - Background Service Worker (Chromium MV3, v1.1.0)
importScripts("focus_filters_core.js");

// Only the installed app, never the dev one. scripts/dev.sh --browser makes the dev copy of this
// extension by rewriting this address.
const CHRONOS_SERVER_URL = "http://127.0.0.1:4545";
const SYNC_BASE_INTERVAL_MS = 1500;
const SYNC_MAX_INTERVAL_MS = 15000;
// App down: a short ceiling, so blocking is back within 5 s of the app returning.
const SYNC_OFFLINE_MAX_MS = 3000;
const SYNC_TIMEOUT_MS = 5000;
let syncInFlightPromise = null;
let syncPending = false;
let syncIntervalMs = SYNC_BASE_INTERVAL_MS;
let syncIntervalTimer = null;
// Páginas do próprio Chronos (release 4545/4546/4548, dev 5545/5546/5548): nunca tratar como site a bloquear.
const CHRONOS_LOCAL_ORIGINS = new Set([
  "http://127.0.0.1:4545",
  "http://127.0.0.1:4546",
  "http://127.0.0.1:4548",
  "http://127.0.0.1:5545",
  "http://127.0.0.1:5546",
  "http://127.0.0.1:5548",
  "http://localhost:4545",
  "http://localhost:4546",
  "http://localhost:4548",
  "http://localhost:5545",
  "http://localhost:5546",
  "http://localhost:5548",
]);
function parseChronosLocalUrl(url) {
  if (typeof url !== "string" || !url) return null;
  try {
    const parsed = new URL(url);
    return CHRONOS_LOCAL_ORIGINS.has(parsed.origin.toLowerCase()) ? parsed : null;
  } catch (_) {
    return null;
  }
}
function isChronosLocalUrl(url) {
  return parseChronosLocalUrl(url) !== null;
}
function isChronosBlockedPageUrl(url) {
  const parsed = parseChronosLocalUrl(url);
  if (parsed === null) return false;
  const p = parsed.pathname.toLowerCase();
  return p === "/blocked" || p === "/blocked.html";
}
const OWN_EXTENSION_PAGES = new Set(["/breath.html", "/classifier.html", "/popup.html"]);
function isOwnExtensionPageUrl(urlStr) {
  if (typeof urlStr !== "string" || !urlStr) return false;
  try {
    const parsed = new URL(urlStr);
    const protocol = (parsed.protocol || "").toLowerCase();
    if (
      protocol !== "chrome-extension:" &&
      protocol !== "moz-extension:" &&
      protocol !== "edge-extension:"
    ) {
      return false;
    }
    const ownPrefix = getOwnExtensionPrefix();
    const lower = urlStr.trim().toLowerCase();
    const ownId =
      typeof chrome !== "undefined" && chrome.runtime && chrome.runtime.id
        ? String(chrome.runtime.id).toLowerCase()
        : "";
    const isOwn =
      (ownPrefix && lower.startsWith(ownPrefix)) ||
      (ownId && parsed.host.toLowerCase() === ownId);
    if (!isOwn) return false;
    return OWN_EXTENSION_PAGES.has((parsed.pathname || "").toLowerCase());
  } catch (_) {
    return false;
  }
}
function isChronosOwnUrl(urlStr) {
  return isChronosLocalUrl(urlStr) || isExtensionBreathUrl(urlStr) || isOwnExtensionPageUrl(urlStr);
}
const INTERNAL_BROWSER_PROTOCOLS = new Set([
  "chrome:",
  "edge:",
  "brave:",
  "opera:",
  "vivaldi:",
  "about:",
  "view-source:",
  "chrome-error:",
  "chrome-search:",
  "devtools:",
]);
function getOwnExtensionPrefix() {
  try {
    if (typeof chrome !== "undefined" && chrome.runtime && typeof chrome.runtime.getURL === "function") {
      const u = chrome.runtime.getURL("");
      if (u) return String(u).toLowerCase();
    }
  } catch (_) {}
  try {
    if (typeof browser !== "undefined" && browser.runtime && typeof browser.runtime.getURL === "function") {
      const u = browser.runtime.getURL("");
      if (u) return String(u).toLowerCase();
    }
  } catch (_) {}
  return "";
}
function isInternalBrowserUrl(urlStr) {
  if (typeof urlStr !== "string") return false;
  const trimmed = urlStr.trim();
  if (!trimmed) return false;
  let parsed;
  try {
    parsed = new URL(trimmed);
  } catch (_) {
    return false;
  }
  const protocol = (parsed.protocol || "").toLowerCase();
  if (INTERNAL_BROWSER_PROTOCOLS.has(protocol)) return true;
  if (protocol === "chrome-extension:" || protocol === "moz-extension:") {
    const ownPrefix = getOwnExtensionPrefix();
    const lower = trimmed.toLowerCase();
    if (ownPrefix && lower.startsWith(ownPrefix)) return false;
    const ownId =
      typeof chrome !== "undefined" && chrome.runtime && chrome.runtime.id
        ? String(chrome.runtime.id).toLowerCase()
        : "";
    if (ownId && parsed.host.toLowerCase() === ownId) return false;
    return true;
  }
  if (protocol === "file:") {
    return (parsed.pathname || "").toLowerCase().endsWith(".pdf");
  }
  if (protocol === "http:" || protocol === "https:") {
    const host = (parsed.hostname || "").toLowerCase();
    const path = (parsed.pathname || "").toLowerCase();
    if (host === "chromewebstore.google.com" || host === "addons.mozilla.org") {
      return true;
    }
    if (host === "microsoftedge.microsoft.com" && (path === "/addons" || path.startsWith("/addons/"))) {
      return true;
    }
  }
  return false;
}
const core = globalThis.ChronosFocusCore;

const DEFAULT_FOCUS_FILTERS = {
  ytBlockShorts: true,
  ytBlockPlayables: true,
  ytEducationalMode: false,
  ytBlockSidebar: false,
  ytBlockComments: false,
  ytShowOnlyEnabled: false,
  ytShowOnlyTypes: [],
  igBlockReels: true,
  igBlockFeed: false,
  igBlockComments: false,
  ttBlockFeed: true,
  rdBlockFeed: false,
  rdBlockComments: false,
  twBlockFeed: false,
  twBlockTrends: false,
  twBlockSensitive: false,
  rdBlockNsfw: false,
  liBlockFeed: false,
  globalGrayscale: false,
  globalBlockNotifications: false,
  hudAlpha: 0.94,
  hudScale: 1.0,
  hudHideToEye: true,
  launcherFilterEnabled: true,
  launcherBlockedTags: [],
  launcherBlockedNames: [],
};

let cachedSites = [];
let isConnected = false;
let apiToken = "";
let authRequired = false;
let antiCheatActive = false;
let antiCheatMode = "OFF";
let cachedAdultFilter = null;
let cachedFocusFilters = null;
let cachedTagDisplayMap = {};
let cachedPrimaryLanguage = "pt-BR";
let cachedQuotaNotice = null;
let lastServerRevision = "";
let filterRevision = 0;
let isStorageHydrated = false;
let sseRunning = false;
let sseAbortController = null;
let sseReconnectTimer = null;
const injectedCssByTab = new Map();
const cssStorage = chrome.storage.session || chrome.storage.local;

let storageHydratedResolve;
const storageHydrated = new Promise((resolve) => {
  storageHydratedResolve = resolve;
});

async function syncCssToTab(tab) {
  await storageHydrated;
  const activeFilters = cachedFocusFilters || DEFAULT_FOCUS_FILTERS;
  if (!tab || !tab.id || !tab.url || !tab.url.startsWith("http") || !activeFilters || !core) {
    return;
  }
  try {
    const parsed = new URL(tab.url);
    if (parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost") return;

    const nextCss = core.buildFocusCss(activeFilters, parsed.hostname, parsed.pathname);
    const storageKey = `chronos_tab_css_${tab.id}`;
    cssStorage.get([storageKey], (stored) => {
      const prevCss = injectedCssByTab.get(tab.id) || (stored && stored[storageKey]) || "";
      if (nextCss === prevCss && injectedCssByTab.get(tab.id) === nextCss) return;

      if (chrome.scripting && chrome.scripting.insertCSS) {
        const done = () => {
          if (nextCss) {
            chrome.scripting
              .insertCSS({
                target: { tabId: tab.id },
                css: nextCss,
                origin: "USER",
              })
              .then(() => {
                injectedCssByTab.set(tab.id, nextCss);
                cssStorage.set({ [storageKey]: nextCss });
              })
              .catch(() => {});
          } else {
            injectedCssByTab.delete(tab.id);
            cssStorage.remove([storageKey]);
          }
        };

        if (prevCss) {
          chrome.scripting
            .removeCSS({
              target: { tabId: tab.id },
              css: prevCss,
              origin: "USER",
            })
            .then(done)
            .catch(done);
        } else {
          done();
        }
      }
    });
  } catch (_) {}
}

function broadcastFocusFilters(filters) {
  if (!filters) return;
  try {
    chrome.tabs.query({}, (tabs) => {
      if (chrome.runtime.lastError || !tabs) return;
      for (const tab of tabs) {
        if (!tab.id) continue;
        syncCssToTab(tab);
        chrome.tabs
          .sendMessage(tab.id, {
            type: "FOCUS_FILTERS_UPDATED",
            filters,
            tagDisplayMap: cachedTagDisplayMap,
            primaryLanguage: cachedPrimaryLanguage,
            antiCheatActive,
            antiCheatMode,
            revision: filterRevision,
            quotaNotice: cachedQuotaNotice,
          })
          .catch(() => {});
      }
    });
  } catch (_) {}
}

const NAV_TIMELINE_MAX_BUFFER = 200;
const NAV_TIMELINE_BATCH_SIZE = 25;
const NAV_TIMELINE_FLUSH_MS = 250;
const NAV_TIMELINE_RETRY_MAX_MS = 4000;
const NAV_TIMELINE_DEBUG_MAX = 100;
const NAV_TIMELINE_DEBUG_WRITE_MS = 1000;
let navTimelineSeq = 0;
let navTimelineBuffer = [];
let navTimelineFlushTimer = null;
let navTimelineMicrotaskScheduled = false;
let navTimelineFlushing = false;
let navTimelineRetryMs = 0; // > 0 after a failed send: only the timer sends, ever more slowly
let navTimelineDisabledUntil = 0;
let navTimelineDebugBuffer = [];
let navTimelineDebugLastWriteAt = 0;
let navTimelineDebugTimer = null;
const activeNavByTab = new Map();

function writeNavTimelineBoot() {
  try {
    const version =
      typeof chrome !== "undefined" &&
      chrome.runtime &&
      typeof chrome.runtime.getManifest === "function"
        ? chrome.runtime.getManifest().version
        : null;
    chrome.storage.local.set({
      navTimelineBoot: {
        ts: Date.now(),
        version,
        url: CHRONOS_SERVER_URL,
      },
    });
  } catch (_) {}
}

function flushNavTimelineDebugToStorage() {
  navTimelineDebugLastWriteAt = Date.now();
  try {
    chrome.storage.local.set({
      navTimelineDebug: navTimelineDebugBuffer.slice(),
    });
  } catch (_) {}
}

function scheduleNavTimelineDebugWrite() {
  const now = Date.now();
  const elapsed = now - navTimelineDebugLastWriteAt;
  if (elapsed >= NAV_TIMELINE_DEBUG_WRITE_MS) {
    if (navTimelineDebugTimer) {
      clearTimeout(navTimelineDebugTimer);
      navTimelineDebugTimer = null;
    }
    flushNavTimelineDebugToStorage();
    return;
  }
  if (!navTimelineDebugTimer) {
    navTimelineDebugTimer = setTimeout(() => {
      navTimelineDebugTimer = null;
      flushNavTimelineDebugToStorage();
    }, Math.max(1, NAV_TIMELINE_DEBUG_WRITE_MS - elapsed));
  }
}

function portFromOriginOrUrl(rawUrl) {
  try {
    const u = new URL(String(rawUrl || ""));
    if (u.port) return Number(u.port);
    return u.protocol === "https:" ? 443 : 80;
  } catch (_) {
    return null;
  }
}

function beginNavContext(tabId, url, source) {
  const t0 = Date.now();
  navTimelineSeq += 1;
  const navId = `${tabId}-${navTimelineSeq}`;
  const ctx = { navId, t0, tabId, url: url || "", source: source || "unknown" };
  if (typeof tabId === "number" && tabId >= 0) {
    activeNavByTab.set(tabId, ctx);
    if (activeNavByTab.size > 100) {
      const oldestKey = activeNavByTab.keys().next().value;
      if (oldestKey !== undefined) activeNavByTab.delete(oldestKey);
    }
  }
  return ctx;
}

function getOrCreateNavContext(tabId, url, source) {
  if (typeof tabId === "number" && tabId >= 0) {
    const existing = activeNavByTab.get(tabId);
    if (existing && (!url || existing.url === url) && Date.now() - existing.t0 < 15000) {
      return existing;
    }
  }
  return beginNavContext(tabId, url, source);
}

function scheduleNavTimelineFlush(deferTimerOnly = false) {
  if (Date.now() < navTimelineDisabledUntil) return;
  if (!deferTimerOnly && !navTimelineRetryMs && !navTimelineMicrotaskScheduled) {
    navTimelineMicrotaskScheduled = true;
    Promise.resolve().then(() => {
      navTimelineMicrotaskScheduled = false;
      flushNavTimeline();
    });
  }
  if (!navTimelineFlushTimer) {
    navTimelineFlushTimer = setTimeout(() => {
      navTimelineFlushTimer = null;
      flushNavTimeline();
    }, navTimelineRetryMs || NAV_TIMELINE_FLUSH_MS);
  }
}

function recordNavTimelineEvent(eventName, navCtx, extra = {}) {
  const now = Date.now();
  if (now < navTimelineDisabledUntil) return;
  const t0 = navCtx && typeof navCtx.t0 === "number" ? navCtx.t0 : now;
  const entry = Object.assign(
    {
      ts: now,
      navId: navCtx ? navCtx.navId : null,
      t0,
      dtMs: Math.max(0, now - t0),
      tabId: navCtx && typeof navCtx.tabId === "number" ? navCtx.tabId : null,
      url: (navCtx && navCtx.url) || null,
      event: eventName,
    },
    extra
  );
  navTimelineBuffer.push(entry);
  if (navTimelineBuffer.length > NAV_TIMELINE_MAX_BUFFER) {
    navTimelineBuffer.splice(0, navTimelineBuffer.length - NAV_TIMELINE_MAX_BUFFER);
  }
  navTimelineDebugBuffer.push(entry);
  if (navTimelineDebugBuffer.length > NAV_TIMELINE_DEBUG_MAX) {
    navTimelineDebugBuffer.splice(0, navTimelineDebugBuffer.length - NAV_TIMELINE_DEBUG_MAX);
  }
  scheduleNavTimelineDebugWrite();
  if (navTimelineBuffer.length >= NAV_TIMELINE_BATCH_SIZE && !navTimelineRetryMs) {
    flushNavTimeline();
  } else {
    scheduleNavTimelineFlush();
  }
}

async function flushNavTimeline() {
  if (navTimelineFlushTimer) {
    clearTimeout(navTimelineFlushTimer);
    navTimelineFlushTimer = null;
  }
  if (navTimelineFlushing || navTimelineBuffer.length === 0) return;
  if (Date.now() < navTimelineDisabledUntil) {
    navTimelineBuffer.length = 0;
    return;
  }
  navTimelineFlushing = true;
  let hadError = false;
  const batch = navTimelineBuffer.splice(0, navTimelineBuffer.length);
  try {
    const resp = await chronosFetch(`${CHRONOS_SERVER_URL}/api/debug/nav-timeline`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ events: batch }),
      keepalive: true,
      skipTimeline: true,
    });
    navTimelineRetryMs = 0;
    if (resp && resp.status === 404) {
      navTimelineDisabledUntil = Date.now() + 60000;
    }
    try {
      chrome.storage.local.set({
        navTimelineLastFlush: {
          ts: Date.now(),
          status: resp ? resp.status : null,
          n: batch.length,
        },
      });
    } catch (_) {}
  } catch (err) {
    hadError = true;
    navTimelineRetryMs = Math.min(NAV_TIMELINE_RETRY_MAX_MS, navTimelineRetryMs * 2 || NAV_TIMELINE_FLUSH_MS);
    try {
      chrome.storage.local.set({
        navTimelineLastFlush: {
          ts: Date.now(),
          erro: err && err.message ? String(err.message) : String(err || "unknown"),
          n: batch.length,
        },
      });
    } catch (_) {}
    if (Date.now() >= navTimelineDisabledUntil && batch.length > 0) {
      navTimelineBuffer = batch.concat(navTimelineBuffer).slice(-NAV_TIMELINE_MAX_BUFFER);
    }
  } finally {
    navTimelineFlushing = false;
    if (navTimelineBuffer.length > 0 && Date.now() >= navTimelineDisabledUntil) {
      scheduleNavTimelineFlush(hadError);
    }
  }
}

async function chronosFetch(url, options = {}) {
  if (!isStorageHydrated) {
    await storageHydrated;
  }
  const headers = Object.assign({}, options.headers || {});
  if (apiToken) {
    headers.Authorization = `Bearer ${apiToken}`;
  }
  const fetchOpts = Object.assign({}, options, { headers });
  delete fetchOpts.navCtx;
  delete fetchOpts.skipTimeline;

  const navCtx = options.navCtx || null;
  const shouldLogTimeline =
    !options.skipTimeline && (!!navCtx || String(url || "").includes("/api/check"));
  const fetchStart = Date.now();
  if (shouldLogTimeline) {
    recordNavTimelineEvent("chronosFetch_start", navCtx, {
      requestUrl: url,
      port: portFromOriginOrUrl(CHRONOS_SERVER_URL),
    });
  }

  let resp;
  try {
    resp = await fetch(url, fetchOpts);
    if (shouldLogTimeline) {
      recordNavTimelineEvent("chronosFetch_attempt", navCtx, {
        port: portFromOriginOrUrl(CHRONOS_SERVER_URL),
        ok: !!(resp && resp.ok),
        status: resp ? resp.status : null,
        durationMs: Date.now() - fetchStart,
        error: null,
      });
    }
  } catch (err) {
    if (shouldLogTimeline || !options.skipTimeline) {
      recordNavTimelineEvent("chronosFetch_attempt", navCtx, {
        port: portFromOriginOrUrl(CHRONOS_SERVER_URL),
        ok: false,
        status: null,
        durationMs: Date.now() - fetchStart,
        error: String((err && err.message) || err),
      });
    }
    if (shouldLogTimeline) {
      recordNavTimelineEvent("chronosFetch_end", navCtx, {
        port: portFromOriginOrUrl(CHRONOS_SERVER_URL),
        ok: false,
        status: null,
        durationMs: Date.now() - fetchStart,
        error: String((err && err.message) || err),
      });
    }
    throw err;
  }

  if (shouldLogTimeline) {
    recordNavTimelineEvent("chronosFetch_end", navCtx, {
      port: portFromOriginOrUrl(CHRONOS_SERVER_URL),
      ok: !!(resp && resp.ok),
      status: resp ? resp.status : null,
      durationMs: Date.now() - fetchStart,
      error: null,
    });
  }

  if (resp && resp.status === 401) {
    const changed = !authRequired || isConnected;
    authRequired = true;
    isConnected = false;
    chrome.storage.local.set({ authRequired: true, isConnected: false });
    if (changed) broadcastStatePush();
  } else if (resp && resp.ok && authRequired) {
    authRequired = false;
    chrome.storage.local.set({ authRequired: false });
  }
  return resp;
}

function broadcastStatePush() {
  try {
    const res = chrome.runtime.sendMessage({
      type: "CHRONOS_STATE_PUSH",
      isConnected,
      authRequired,
      hasApiToken: !!apiToken,
      apiToken,
      antiCheatActive,
      antiCheatMode,
      sites: cachedSites,
      focusFilters: cachedFocusFilters || DEFAULT_FOCUS_FILTERS,
      tagDisplayMap: cachedTagDisplayMap,
      primaryLanguage: cachedPrimaryLanguage,
      revision: filterRevision,
      quotaNotice: cachedQuotaNotice,
      serverUrl: CHRONOS_SERVER_URL,
    });
    if (res && typeof res.catch === "function") res.catch(() => {});
  } catch (_) {}
}

const browserAction = chrome.action || chrome.browserAction;

writeNavTimelineBoot();

chrome.storage.local.get(
  [
    "cachedSites",
    "isConnected",
    "chronosApiToken",
    "authRequired",
    "focusFilters",
    "tagDisplayMap",
    "primaryLanguage",
    "filterRevision",
    "antiCheatActive",
    "antiCheatMode",
    "adultFilter",
    "chronosServerUrl",
    "navTimelineDebug",
  ],
  (result) => {
    if (result && result.chronosServerUrl !== undefined) {
      // Old versions remembered a port here and could stay on the dev app.
      try {
        chrome.storage.local.remove(["chronosServerUrl"]);
      } catch (_) {}
    }
    if (result && Array.isArray(result.navTimelineDebug)) {
      navTimelineDebugBuffer = result.navTimelineDebug
        .concat(navTimelineDebugBuffer)
        .slice(-NAV_TIMELINE_DEBUG_MAX);
    }
    if (result && typeof result.chronosApiToken === "string") {
      apiToken = result.chronosApiToken.trim();
    }
    if (result && typeof result.authRequired === "boolean") {
      authRequired = result.authRequired;
    }
    if (result && Array.isArray(result.cachedSites)) {
      cachedSites = result.cachedSites;
      isConnected = !!result.isConnected;
    }
    if (result && result.focusFilters) {
      cachedFocusFilters = result.focusFilters;
      filterRevision = typeof result.filterRevision === "number" ? result.filterRevision : 1;
    }
    if (result && result.tagDisplayMap && typeof result.tagDisplayMap === "object") {
      cachedTagDisplayMap = result.tagDisplayMap;
    }
    if (result && typeof result.primaryLanguage === "string" && result.primaryLanguage) {
      cachedPrimaryLanguage = result.primaryLanguage;
    }
    if (result && typeof result.antiCheatActive === "boolean") {
      antiCheatActive = result.antiCheatActive;
    }
    if (result && typeof result.antiCheatMode === "string") {
      antiCheatMode = result.antiCheatMode;
    }
    if (result && result.adultFilter && typeof result.adultFilter === "object") {
      cachedAdultFilter = result.adultFilter;
    }
    isStorageHydrated = true;
    if (storageHydratedResolve) storageHydratedResolve();
    startSseStream();
  }
);

function getActiveTabInfo() {
  return new Promise((resolve) => {
    try {
      if (chrome.windows && chrome.windows.getLastFocused) {
        chrome.windows.getLastFocused({ populate: false }, (win) => {
          if (chrome.runtime.lastError) {
            // Ignora "No last-focused window" quando nenhuma janela está ativa.
          }
          const isWindowFocused = !!(win && win.focused);
          chrome.tabs.query({}, (tabs) => {
            if (chrome.runtime.lastError || !tabs) {
              resolve({ url: "", title: "", audibleUrl: "", audibleTitle: "" });
              return;
            }
            const focusedActiveTab = isWindowFocused
              ? tabs.find((t) => t.active && t.windowId === win.id)
              : null;
            const audibleTab = tabs.find((t) => t.audible);
            resolve({
              url: focusedActiveTab ? focusedActiveTab.url || focusedActiveTab.pendingUrl || "" : "",
              title: focusedActiveTab ? focusedActiveTab.title || "" : "",
              audibleUrl: audibleTab ? audibleTab.url || "" : "",
              audibleTitle: audibleTab ? audibleTab.title || "" : "",
            });
          });
        });
      } else {
        chrome.tabs.query({ active: true, currentWindow: true }, (tabs) => {
          if (chrome.runtime.lastError || !tabs || tabs.length === 0) {
            resolve({ url: "", title: "", audibleUrl: "", audibleTitle: "" });
            return;
          }
          const activeTab = tabs[0];
          chrome.tabs.query({ audible: true }, (audibleTabs) => {
            const audibleTab = audibleTabs && audibleTabs.length > 0 ? audibleTabs[0] : null;
            resolve({
              url: activeTab ? activeTab.url || activeTab.pendingUrl || "" : "",
              title: activeTab ? activeTab.title || "" : "",
              audibleUrl: audibleTab ? audibleTab.url || "" : "",
              audibleTitle: audibleTab ? audibleTab.title || "" : "",
            });
          });
        });
      }
    } catch (_) {
      resolve({ url: "", title: "", audibleUrl: "", audibleTitle: "" });
    }
  });
}

const KNOWN_APP_DOMAINS = {
  youtube: ["youtube.com", "m.youtube.com", "youtu.be"],
  instagram: ["instagram.com"],
  tiktok: ["tiktok.com"],
  reddit: ["reddit.com"],
  twitter: ["twitter.com", "x.com"],
  x: ["x.com", "twitter.com"],
  facebook: ["facebook.com"],
  twitch: ["twitch.tv"],
  discord: ["discord.com"],
  netflix: ["netflix.com"],
  spotify: ["open.spotify.com", "spotify.com"],
  whatsapp: ["web.whatsapp.com"],
  telegram: ["web.telegram.org"],
};

function knownDomainsForApp(appStr) {
  const s = String(appStr || "").trim().toLowerCase();
  if (!s) return [];
  const base = s.split(/[\\/]/).pop() || s;
  const baseNoExe = base.endsWith(".exe") ? base.slice(0, -4) : base;
  const out = [];
  for (const key of Object.keys(KNOWN_APP_DOMAINS)) {
    const hit = key === "x"
      ? (s === "x" || baseNoExe === "x")
      : s.includes(key);
    if (hit) {
      for (const dom of KNOWN_APP_DOMAINS[key]) {
        out.push(dom);
      }
    }
  }
  return out;
}

function extractSitePatterns(site) {
  const result = new Set();
  const raw = (site.pattern || "").trim();

  if (raw.startsWith("{")) {
    try {
      const parsed = JSON.parse(raw);
      if (parsed && Array.isArray(parsed.sites)) {
        for (const s of parsed.sites) {
          const clean = String(s).trim().toLowerCase();
          if (clean) result.add(clean);
        }
      }
      if (parsed && Array.isArray(parsed.keywords)) {
        for (const k of parsed.keywords) {
          const clean = String(k).trim().toLowerCase();
          if (clean) result.add(clean);
        }
      }
      if (parsed && Array.isArray(parsed.apps)) {
        for (const app of parsed.apps) {
          const appName = typeof app === "string" ? app : String((app && app.name) || "");
          const appExec = typeof app === "string" ? "" : String((app && app.exec) || "");
          for (const dom of knownDomainsForApp(appName)) result.add(dom);
          for (const dom of knownDomainsForApp(appExec)) result.add(dom);
        }
      }
      return Array.from(result);
    } catch (_) {
      return [];
    }
  }

  const type = (site.targetType || "SITE").toUpperCase();
  if (type === "APP") {
    return knownDomainsForApp(site.displayName || site.entityId || "");
  }

  const list = raw
    .split(",")
    .map((p) => p.trim().toLowerCase())
    .filter(Boolean);
  if (list.length === 0 && site.entityId) {
    list.push(site.entityId.toLowerCase());
  }
  return list;
}

function scheduleSseReconnect(delayMs = 2000) {
  if (sseReconnectTimer) return;
  sseReconnectTimer = setTimeout(() => {
    sseReconnectTimer = null;
    startSseStream();
  }, delayMs);
}

function handleSseEventBlock(rawBlock) {
  const lines = String(rawBlock || "").split("\n");
  let eventName = "message";
  const dataParts = [];
  for (const line of lines) {
    if (!line || line.startsWith(":")) continue;
    if (line.startsWith("event:")) {
      eventName = line.slice(6).trim();
    } else if (line.startsWith("data:")) {
      dataParts.push(line.slice(5).trim());
    }
  }
  if (!dataParts.length) return;
  try {
    const data = JSON.parse(dataParts.join("\n"));
    if (eventName === "chronos_update" && data && typeof data === "object") {
      let changed = false;
      if (typeof data.antiCheatActive === "boolean") {
        if (antiCheatActive !== data.antiCheatActive) {
          changed = true;
        }
        antiCheatActive = data.antiCheatActive;
      }
      if (typeof data.antiCheatMode === "string" && data.antiCheatMode) {
        if (antiCheatMode !== data.antiCheatMode) {
          changed = true;
        }
        antiCheatMode = data.antiCheatMode;
      }
      if (data.tagDisplayMap && typeof data.tagDisplayMap === "object") {
        cachedTagDisplayMap = data.tagDisplayMap;
        changed = true;
      }
      if (typeof data.primaryLanguage === "string" && data.primaryLanguage) {
        cachedPrimaryLanguage = data.primaryLanguage;
      }
      if (data.focusFilters) {
        const nextJson = JSON.stringify(data.focusFilters);
        const prevJson = JSON.stringify(cachedFocusFilters);
        if (nextJson !== prevJson) {
          filterRevision += 1;
          changed = true;
        }
        cachedFocusFilters = data.focusFilters;
      }
      if (data.adultFilter !== undefined) {
        cachedAdultFilter = data.adultFilter;
        chrome.storage.local.set({ adultFilter: cachedAdultFilter });
        syncYoutubeRestrictRule(Boolean(cachedAdultFilter && cachedAdultFilter.safeSearch));
      }
      cachedQuotaNotice = data.quotaNotice || null;
      if (data.revision && data.revision !== lastServerRevision) {
        lastServerRevision = String(data.revision);
        filterRevision += 1;
        changed = true;
      }
      isConnected = true;
      chrome.storage.local.set({
        isConnected: true,
        antiCheatActive,
        antiCheatMode,
        focusFilters: cachedFocusFilters,
        tagDisplayMap: cachedTagDisplayMap,
        primaryLanguage: cachedPrimaryLanguage,
        filterRevision,
      });
      if (changed) {
        broadcastFocusFilters(cachedFocusFilters);
        broadcastStatePush();
        syncWithChronos();
      }
    }
  } catch (_) {}
}

async function startSseStream() {
  if (sseRunning) return;
  sseRunning = true;
  if (sseAbortController) {
    try {
      sseAbortController.abort();
    } catch (_) {}
  }
  sseAbortController = new AbortController();
  try {
    const resp = await chronosFetch(`${CHRONOS_SERVER_URL}/api/events`, {
      method: "GET",
      headers: { Accept: "text/event-stream" },
      cache: "no-store",
      signal: sseAbortController.signal,
    });
    if (resp && resp.status === 401) {
      sseRunning = false;
      scheduleSseReconnect(10000);
      return;
    }
    if (!resp.ok || !resp.body || typeof resp.body.getReader !== "function") {
      throw new Error("SSE stream unavailable");
    }
    const reader = resp.body.getReader();
    const decoder = new TextDecoder("utf-8");
    let buffer = "";
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true }).replace(/\r\n/g, "\n");
      let sepIdx = buffer.indexOf("\n\n");
      while (sepIdx !== -1) {
        const block = buffer.slice(0, sepIdx);
        buffer = buffer.slice(sepIdx + 2);
        handleSseEventBlock(block);
        sepIdx = buffer.indexOf("\n\n");
      }
    }
    sseRunning = false;
    scheduleSseReconnect(800);
  } catch (_) {
    sseRunning = false;
    scheduleSseReconnect(2500);
  }
}

let cachedReporterId = null;
function getReporterId() {
  if (cachedReporterId) return Promise.resolve(cachedReporterId);
  return new Promise((resolve) => {
    try {
      chrome.storage.local.get(["chronos_reporter_id"], (res) => {
        let id = res && res.chronos_reporter_id;
        if (!id) {
          id = Math.random().toString(36).slice(2) + Date.now().toString(36);
          chrome.storage.local.set({ chronos_reporter_id: id });
        }
        cachedReporterId = id;
        resolve(id);
      });
    } catch (_) {
      cachedReporterId = cachedReporterId || "unknown";
      resolve(cachedReporterId);
    }
  });
}

// Which browser this extension runs in (the app opens the incognito permission page
// only where it is missing).
function detectBrowserName() {
  try {
    if (typeof browser !== "undefined" && browser.runtime && browser.runtime.getBrowserInfo) return "firefox";
    if (navigator.brave) return "brave";
    const ua = navigator.userAgent || "";
    if (/Edg\//.test(ua)) return "edge";
    if (/OPR\//.test(ua)) return "opera";
    if (/Vivaldi/.test(ua)) return "vivaldi";
    const brands = (navigator.userAgentData && navigator.userAgentData.brands) || [];
    if (brands.some((b) => /Google Chrome/.test(b.brand))) return "chrome";
    if (brands.some((b) => /Chromium/.test(b.brand))) return "chromium";
    if (/Firefox\//.test(ua)) return "firefox";
  } catch (_) {}
  return "chromium";
}

async function isIncognitoAllowed() {
  try {
    const api = typeof browser !== "undefined" && browser.extension ? browser.extension : chrome.extension;
    if (!api || typeof api.isAllowedIncognitoAccess !== "function") return null;
    const res = api.isAllowedIncognitoAccess();
    if (res && typeof res.then === "function") return !!(await res);
    return await new Promise((resolve) => api.isAllowedIncognitoAccess((v) => resolve(!!v)));
  } catch (_) {
    return null;
  }
}

function scheduleNextSyncTick() {
  if (syncIntervalTimer) {
    clearTimeout(syncIntervalTimer);
  }
  syncIntervalTimer = setTimeout(() => {
    syncIntervalTimer = null;
    syncWithChronos();
  }, syncIntervalMs);
}

function syncWithChronos() {
  if (syncInFlightPromise) {
    syncPending = true;
    return syncInFlightPromise;
  }
  syncInFlightPromise = (async () => {
    try {
      do {
        syncPending = false;
        await performSyncWithChronos();
      } while (syncPending);
    } finally {
      syncInFlightPromise = null;
      scheduleNextSyncTick();
    }
  })();
  return syncInFlightPromise;
}

// Grace windows granted here, by order. A /api/status asked before "Open" and answered after it
// still says "needs breath" and would send the tab that has just opened back to the breath page.
const breathGrants = new Map();
let breathGrantSeq = 0;

function keepNewerBreathGrants(sites, seqAtRequest) {
  return sites.map((s) => {
    const grant = s && breathGrants.get(s.entityId);
    return grant && grant.seq > seqAtRequest
      ? Object.assign({}, s, { breathGraceUntil: grant.graceUntil })
      : s;
  });
}

async function performSyncWithChronos() {
  await storageHydrated;
  if (!sseRunning && !sseReconnectTimer) {
    startSseStream();
  }
  try {
    const activeTab = await getActiveTabInfo();
    const controller = new AbortController();
    const timeoutId = setTimeout(() => controller.abort(), SYNC_TIMEOUT_MS);

    const qs = new URLSearchParams();
    // Identifies this browser so another browser's "nothing playing" report cannot erase
    // the tab playing audio here.
    qs.set("reporter", await getReporterId());
    // Incognito stays available only while this extension may run there (Chronos
    // re-blocks incognito when the permission is turned off).
    const incognitoAllowed = await isIncognitoAllowed();
    if (incognitoAllowed !== null) qs.set("incognito", incognitoAllowed ? "1" : "0");
    // Browser + installed version: the app shows the real version per browser.
    qs.set("browser", detectBrowserName());
    qs.set("ver", chrome.runtime.getManifest().version);
    if (activeTab.url && activeTab.url.startsWith("http") && !isChronosLocalUrl(activeTab.url)) {
      qs.set("activeUrl", activeTab.url);
      qs.set("activeTitle", activeTab.title || "");
    }
    qs.set("internalTab", isInternalBrowserUrl(activeTab.url) ? "1" : "0");
    if (activeTab.audibleUrl && activeTab.audibleUrl.startsWith("http") && !isChronosLocalUrl(activeTab.audibleUrl)) {
      qs.set("audibleUrl", activeTab.audibleUrl);
      qs.set("audibleTitle", activeTab.audibleTitle || "");
    }

    const statusUrl = qs.toString()
      ? `${CHRONOS_SERVER_URL}/api/status?${qs.toString()}`
      : `${CHRONOS_SERVER_URL}/api/status`;

    let resp;
    const syncStartMs = Date.now();
    const grantSeqAtRequest = breathGrantSeq;
    let refused = false;
    try {
      resp = await chronosFetch(statusUrl, {
        signal: controller.signal,
      });
    } catch (err) {
      refused = !controller.signal.aborted;
      throw err;
    } finally {
      clearTimeout(timeoutId);
      const elapsedMs = Date.now() - syncStartMs;
      if (refused) {
        syncIntervalMs = isConnected
          ? SYNC_BASE_INTERVAL_MS
          : Math.min(SYNC_OFFLINE_MAX_MS, syncIntervalMs * 2);
      } else if (elapsedMs > SYNC_BASE_INTERVAL_MS) {
        syncIntervalMs = Math.min(SYNC_MAX_INTERVAL_MS, syncIntervalMs * 2);
      } else {
        syncIntervalMs = SYNC_BASE_INTERVAL_MS;
      }
    }

    if (resp.ok) {
      const data = await resp.json();
      cachedSites = keepNewerBreathGrants(data.sites || [], grantSeqAtRequest);
      antiCheatActive = data.antiCheatActive === true;
      antiCheatMode =
        typeof data.antiCheatMode === "string"
          ? data.antiCheatMode
          : antiCheatActive
            ? "CHALLENGE"
            : "OFF";
      if (data.tagDisplayMap && typeof data.tagDisplayMap === "object") {
        cachedTagDisplayMap = data.tagDisplayMap;
      }
      if (typeof data.primaryLanguage === "string" && data.primaryLanguage) {
        cachedPrimaryLanguage = data.primaryLanguage;
      }
      if (data.revision) {
        lastServerRevision = String(data.revision);
      }
      if (data.focusFilters) {
        const nextJson = JSON.stringify(data.focusFilters);
        const prevJson = JSON.stringify(cachedFocusFilters);
        if (nextJson !== prevJson) {
          filterRevision += 1;
        }
        cachedFocusFilters = data.focusFilters;
      }
      if (data.adultFilter !== undefined) {
        cachedAdultFilter = data.adultFilter;
        syncYoutubeRestrictRule(Boolean(cachedAdultFilter && cachedAdultFilter.safeSearch));
      }
      cachedQuotaNotice = data.quotaNotice || null;
      maybeUpdateExtension(data.extensionUpdate);
      isConnected = true;
      chrome.storage.local.set({
        cachedSites,
        isConnected: true,
        antiCheatActive,
        antiCheatMode,
        focusFilters: cachedFocusFilters,
        adultFilter: cachedAdultFilter,
        tagDisplayMap: cachedTagDisplayMap,
        primaryLanguage: cachedPrimaryLanguage,
        filterRevision,
        lastSync: Date.now(),
      });
      broadcastFocusFilters(cachedFocusFilters);
      broadcastStatePush();
      checkOpenTabsAgainstBlockedRules();
      updateBadge();
    }
  } catch (err) {
    const wasConnected = isConnected;
    isConnected = false;
    if (!cachedFocusFilters) {
      cachedFocusFilters = { ...DEFAULT_FOCUS_FILTERS };
    }
    if (wasConnected) chrome.storage.local.set({ isConnected: false });
    updateBadge();
  }
}

function cleanSiteOrKeywordItem(raw) {
  let s = String(raw || "").trim().toLowerCase();
  if (s.startsWith("https://")) s = s.slice(8);
  else if (s.startsWith("http://")) s = s.slice(7);
  else if (s.startsWith("webapp://")) s = s.slice(9);
  while (s.startsWith("www.")) s = s.slice(4);
  return s.replace(/\/+$/, "");
}

function normalizeDomainHost(rawHost) {
  let h = String(rawHost || "").trim().toLowerCase();
  while (h.startsWith("www.")) h = h.slice(4);
  h = h.replace(/\.+$/, "");
  if (!h) return "";
  try {
    const ascii = new URL("http://" + h).hostname.toLowerCase();
    return ascii.replace(/^www\./, "").replace(/\.+$/, "");
  } catch (_) {
    return h;
  }
}

function hostMatchesDomain(urlHost, targetDomain) {
  const h = normalizeDomainHost(urlHost);
  const d = normalizeDomainHost(targetDomain);
  return !!h && !!d && (h === d || h.endsWith("." + d));
}

function isSiteDomainPattern(raw) {
  const clean = cleanSiteOrKeywordItem(raw);
  if (!clean || /\s/.test(clean)) return false;
  const hostPart = clean.split(/[/?#]/)[0];
  const atIdx = hostPart.lastIndexOf("@");
  const noAuth = atIdx >= 0 ? hostPart.slice(atIdx + 1) : hostPart;
  const host = noAuth.split(":")[0].replace(/\.+$/, "");
  return host.includes(".") && !host.startsWith(".") && !host.endsWith(".");
}

function extractPatternHostAndPath(cleanPat) {
  const slashIdx = cleanPat.indexOf("/");
  const hostPort = slashIdx >= 0 ? cleanPat.slice(0, slashIdx) : cleanPat;
  const rawPath = slashIdx >= 0 ? cleanPat.slice(slashIdx + 1) : "";
  const beforeQueryHost = hostPort.split(/[?#]/)[0];
  const atIdx = beforeQueryHost.lastIndexOf("@");
  const noAuth = atIdx >= 0 ? beforeQueryHost.slice(atIdx + 1) : beforeQueryHost;
  const targetHost = noAuth.split(":")[0].replace(/^www\./, "").replace(/\.+$/, "");
  const targetPath = slashIdx >= 0
    ? rawPath.split(/[?#]/)[0].replace(/^\/+|\/+$/g, "")
    : "";
  return { targetHost, targetPath, hasSlash: slashIdx >= 0 };
}

function matchesSiteOrKeyword(pat, parsedUrl, urlStr, titleStr = "") {
  const clean = cleanSiteOrKeywordItem(pat);
  if (!clean) return false;
  const full = String(urlStr || "").trim().toLowerCase();
  const titleLower = String(titleStr || "").toLowerCase();

  if (isSiteDomainPattern(clean)) {
    const urlHost = (parsedUrl.hostname || "").toLowerCase();
    const { targetHost, targetPath, hasSlash } = extractPatternHostAndPath(clean);
    if (!hostMatchesDomain(urlHost, targetHost)) return false;
    if (!hasSlash || !targetPath) return true;
    const urlPath = (parsedUrl.pathname || "").toLowerCase().replace(/^\/+|\/+$/g, "");
    return urlPath === targetPath || urlPath.startsWith(targetPath + "/");
  }

  return (!!full && full.includes(clean)) || (!!titleLower && titleLower.includes(clean));
}

function matchAnyRule(urlStr, titleStr = "") {
  if (!urlStr || !/^https?:/i.test(urlStr)) return null;

  try {
    const parsed = new URL(urlStr);
    const host = parsed.hostname.toLowerCase();

    if (host === "127.0.0.1" || host === "localhost") return null;

    return pickRule(
      cachedSites.filter((site) =>
        extractSitePatterns(site).some((pat) => matchesSiteOrKeyword(pat, parsed, urlStr, titleStr))
      )
    );
  } catch (_) {}

  return null;
}

// The server decides: a rule outside its active days (or whitelisted as a whole) comes with
// isBlocked=false even with no time left. remainingSeconds only matters without isBlocked.
function isRuleBlocked(rule) {
  if (typeof rule.isBlocked === "boolean") return rule.isBlocked;
  return rule.remainingSeconds !== undefined && rule.remainingSeconds <= 0;
}

// Several rules for the same site, same order as the server (_findMatchedSiteRule): blocked;
// asking for a breath (not in its grace window); least time left. A rule that is idle today
// (0 s, not blocked) only counts alone. Tie: the first one.
function pickRule(rules) {
  const left = (r) => (typeof r.remainingSeconds === "number" ? r.remainingSeconds : Infinity);
  const rank = (r) => (isRuleBlocked(r) ? 0 : left(r) <= 0 ? 3 : needsBreath(r) ? 1 : 2);
  let best = null;
  for (const r of rules) {
    const order = best ? rank(r) - rank(best) : -1;
    if (order < 0 || (order === 0 && left(r) < left(best))) best = r;
  }
  return best;
}

function needsBreath(rule) {
  if (!rule.requiresBreath || Number(rule.breathSeconds || 0) <= 0) return false;
  return !(Number(rule.breathGraceUntil || 0) > Math.floor(Date.now() / 1000));
}

// URLs the server said are whitelisted (url -> last confirmation). /api/status carries only
// the rules, so without this the cached rule keeps blocking a site the user has allowed.
// Every entry comes from /api/check; open tabs are asked again by the poll.
const whitelistedUrls = new Map();
const WHITELIST_RECHECK_MS = 5000;

function rememberWhitelistVerdict(tabId, urlStr, whitelisted) {
  whitelistedUrls.delete(urlStr);
  if (!whitelisted) return;
  whitelistedUrls.set(urlStr, Date.now());
  if (whitelistedUrls.size > 300) whitelistedUrls.delete(whitelistedUrls.keys().next().value);
  // The cached rule may have sent this tab to /blocked (or breath) before the answer arrived.
  getTabStateForCheck(tabId).then((tab) => {
    const current = (tab && (tab.pendingUrl || tab.url)) || "";
    if (getChronosPageTargetUrl(current) !== urlStr) return;
    if (/[?&]entity=(?:adult_filter|launcher_filter|filter_guard)(?:&|$)/.test(current)) return;
    try {
      const p = chrome.tabs.update(tabId, { url: urlStr });
      if (p && typeof p.catch === "function") p.catch(() => {});
    } catch (_) {}
  });
}

function matchBlockedRule(urlStr, titleStr = "") {
  if (isChronosOwnUrl(urlStr) || whitelistedUrls.has(urlStr)) return null;
  const matched = matchAnyRule(urlStr, titleStr);
  return matched && isRuleBlocked(matched) ? matched : null;
}

function isExtensionBreathUrl(urlStr) {
  if (typeof urlStr !== "string" || !urlStr) return false;
  const runtime =
    typeof chrome !== "undefined" && chrome.runtime && typeof chrome.runtime.getURL === "function"
      ? chrome.runtime
      : null;
  if (!runtime) return false;
  return urlStr.startsWith(runtime.getURL("breath.html"));
}

function matchBreathRule(urlStr, titleStr = "") {
  if (!urlStr || isChronosOwnUrl(urlStr) || whitelistedUrls.has(urlStr)) return null;
  const matched = matchAnyRule(urlStr, titleStr);
  return matched && !isRuleBlocked(matched) && needsBreath(matched) ? matched : null;
}

function buildBreathPageUrl(originalUrl, matchedRule) {
  return (
    chrome.runtime.getURL("breath.html") +
    `?entity=${encodeURIComponent(matchedRule.entityId)}` +
    `&name=${encodeURIComponent(matchedRule.displayName || matchedRule.entityId)}` +
    `&secs=${encodeURIComponent(matchedRule.breathSeconds)}` +
    `&url=${encodeURIComponent(originalUrl)}` +
    `&lang=${encodeURIComponent(cachedPrimaryLanguage || "pt-BR")}`
  );
}

function redirectToBreathPage(tabId, originalUrl, matchedRule, pathName = "unknown", navCtx = null) {
  const breathUrl = buildBreathPageUrl(originalUrl, matchedRule);
  recordNavTimelineEvent(
    "redirectToBreathPage",
    navCtx || getOrCreateNavContext(tabId, originalUrl, pathName),
    {
      path: pathName,
      entityId: matchedRule ? matchedRule.entityId : null,
      breathUrl,
    }
  );
  try {
    const p = chrome.tabs.update(tabId, { url: breathUrl });
    if (p && typeof p.catch === "function") p.catch(() => {});
  } catch (_) {}
}

function updateBadge() {
  if (!browserAction || !browserAction.setBadgeText) return;

  chrome.tabs.query({ active: true, currentWindow: true }, (tabs) => {
    if (chrome.runtime.lastError || !tabs || !tabs[0] || !tabs[0].url) {
      browserAction.setBadgeText({ text: "" });
      return;
    }

    const currentTab = tabs[0];
    const matched = matchAnyRule(currentTab.url, currentTab.title);

    if (!matched || whitelistedUrls.has(currentTab.url)) {
      browserAction.setBadgeText({ text: "" });
      return;
    }

    if (isRuleBlocked(matched)) {
      browserAction.setBadgeText({ text: "BLOQ" });
      if (browserAction.setBadgeBackgroundColor) {
        browserAction.setBadgeBackgroundColor({ color: "#E53935" });
      }
    } else {
      const rem = matched.remainingSeconds || 0;
      const m = Math.ceil(rem / 60);
      const text = m > 60 ? `${Math.floor(m / 60)}h` : `${m}m`;
      browserAction.setBadgeText({ text });
      if (browserAction.setBadgeBackgroundColor) {
        browserAction.setBadgeBackgroundColor({
          color: m <= 5 ? "#E53935" : m <= 15 ? "#FB8C00" : "#43A047",
        });
      }
    }
  });
}

const recentBlockRedirects = new Map();

function extractSiteHost(urlStr, fallback) {
  try {
    const host = (new URL(urlStr).hostname || "").replace(/^www\./i, "").trim();
    if (host) return host;
  } catch (_) {}
  return fallback || "";
}

function redirectToBlockPage(tabId, originalUrl, matchedRule, pathName = "unknown", navCtx = null) {
  const ruleName = matchedRule.displayName || matchedRule.entityId || "";
  const siteHost = extractSiteHost(originalUrl, ruleName);
  const blockReason =
    matchedRule && typeof matchedRule.blockReason === "string"
      ? matchedRule.blockReason.trim()
      : "";
  const reasonQuery = blockReason ? `&reason=${encodeURIComponent(blockReason)}` : "";
  const blockUrl =
    `${CHRONOS_SERVER_URL}/blocked?entity=${encodeURIComponent(
      matchedRule.entityId
    )}&site=${encodeURIComponent(
      siteHost
    )}&rule=${encodeURIComponent(
      ruleName
    )}${reasonQuery}&url=${encodeURIComponent(originalUrl)}`;

  const now = Date.now();
  const prev = recentBlockRedirects.get(tabId);
  const deduplicated = !!(prev && prev.url === blockUrl && now - prev.at < 500);
  recordNavTimelineEvent(
    "redirectToBlockPage",
    navCtx || getOrCreateNavContext(tabId, originalUrl, pathName),
    {
      path: pathName,
      entityId: matchedRule ? matchedRule.entityId : null,
      blockUrl,
      deduplicated,
    }
  );
  if (deduplicated) {
    return;
  }
  recentBlockRedirects.set(tabId, { url: blockUrl, at: now });
  if (recentBlockRedirects.size > 50) {
    for (const [k, v] of recentBlockRedirects) {
      if (now - v.at > 2000) recentBlockRedirects.delete(k);
    }
  }

  chrome.tabs.update(tabId, { url: blockUrl });
}

const launcherNavInflight = new Set();
let launcherTagMapLoaded = false;

function ensureBackgroundTagMap() {
  if (launcherTagMapLoaded || !core || !core.launcherDomFilter) return;
  launcherTagMapLoaded = true;
  chronosFetch(`${CHRONOS_SERVER_URL}/api/launchers/tags`)
    .then((r) => (r.ok ? r.json() : null))
    .then((data) => {
      if (data && data.tagMap && typeof core.launcherDomFilter.setTagCatalogMap === "function") {
        core.launcherDomFilter.setTagCatalogMap(data.tagMap);
      } else {
        launcherTagMapLoaded = false;
      }
    })
    .catch(() => {
      launcherTagMapLoaded = false;
    });
}

function redirectToLauncherBlockPage(tabId, origUrl, siteLabel, reason, pathName = "unknown", navCtx = null) {
  const targetUrl =
    `${CHRONOS_SERVER_URL}/blocked?entity=launcher_filter` +
    `&site=${encodeURIComponent(siteLabel || "Jogo")}` +
    `&reason=${encodeURIComponent(reason || "Conte\u00fado bloqueado por filtro de launcher")}` +
    `&url=${encodeURIComponent(origUrl)}`;
  recordNavTimelineEvent(
    "redirect",
    navCtx || getOrCreateNavContext(tabId, origUrl, pathName),
    { path: pathName, targetUrl }
  );
  try {
    const p = chrome.tabs.update(tabId, { url: targetUrl });
    if (p && typeof p.catch === "function") p.catch(() => {});
  } catch (_) {}
}

function checkLauncherNavigationRedirect(tabId, urlStr, pathPrefix = "unknown", navCtx = null) {
  if (!cachedFocusFilters || !core || !core.launcherDomFilter || !urlStr) return false;
  if (!cachedFocusFilters.launcherFilterEnabled) return false;
  const hasRules =
    (Array.isArray(cachedFocusFilters.launcherBlockedTags) && cachedFocusFilters.launcherBlockedTags.length > 0) ||
    (Array.isArray(cachedFocusFilters.launcherBlockedNames) && cachedFocusFilters.launcherBlockedNames.length > 0);
  if (!hasRules) return false;

  try {
    const parsed = new URL(urlStr);
    const host = (parsed.hostname || "").toLowerCase();
    const ldf = core.launcherDomFilter;
    if (!ldf.isLauncherStoreHost || !ldf.isLauncherStoreHost(host)) return false;

    ensureBackgroundTagMap();
    const info = ldf.extractPageGameInfo(null, urlStr, host);
    if (!info || !info.isSingleGamePage) return false;

    const localHit = ldf.matchLocalGame(info.title, info.siteTags, cachedFocusFilters);
    if (localHit) {
      redirectToLauncherBlockPage(
        tabId,
        urlStr,
        info.title || (info.siteTags && info.siteTags[0]) || host,
        localHit.reason,
        `${pathPrefix}:launcher_filter`,
        navCtx
      );
      return true;
    }

    if (
      info.appId ||
      info.hasUrlTagHub ||
      (!info.isSearchQuery &&
        info.title &&
        !(ldf.isGenericStorefrontTitle && ldf.isGenericStorefrontTitle(info.title)))
    ) {
      const inflightKey = `${tabId}:${urlStr}`;
      if (launcherNavInflight.has(inflightKey)) return false;
      launcherNavInflight.add(inflightKey);
      chronosFetch(`${CHRONOS_SERVER_URL}/api/launchers/resolve`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        keepalive: true,
        body: JSON.stringify({
          items: [
            {
              id: "nav",
              appId: info.appId,
              url: urlStr,
              title: info.title || "",
              siteTags: info.siteTags || [],
              siteTagIds: info.siteTagIds || [],
              isSingleGamePage: true,
              isSearchQuery: !!info.isSearchQuery,
            },
          ],
        }),
      })
        .then((r) => (r.ok ? r.json() : null))
        .then((resData) => {
          const hit = resData && Array.isArray(resData.results) ? resData.results[0] : null;
          if (hit && hit.blocked) {
            // The lookup may take seconds: only block if the tab is still on that page.
            withTabOnExpectedUrl(tabId, urlStr, () => {
              redirectToLauncherBlockPage(
                tabId,
                urlStr,
                hit.title || info.title || host,
                hit.reason || "Filtro de launcher ativo",
                `${pathPrefix}:launcher_filter_async`,
                navCtx
              );
            }, navCtx);
          }
        })
        .catch(() => {})
        .finally(() => {
          setTimeout(() => launcherNavInflight.delete(inflightKey), 1500);
        });
    }
  } catch (_) {}
  return false;
}

function redirectIfFilteredRoute(tabId, urlStr, pathPrefix = "unknown", navCtx = null) {
  if (!cachedFocusFilters || !core || !urlStr) return false;
  try {
    const parsed = new URL(urlStr);
    const target = core.getRedirectTarget(
      cachedFocusFilters,
      parsed.hostname,
      parsed.pathname,
      parsed.origin
    );
    if (target && target !== urlStr) {
      recordNavTimelineEvent(
        "redirect",
        navCtx || getOrCreateNavContext(tabId, urlStr, pathPrefix),
        { path: `${pathPrefix}:focus_filter`, targetUrl: target }
      );
      chrome.tabs.update(tabId, { url: target }).catch(() => {});
      return true;
    }
  } catch (_) {}
  return checkLauncherNavigationRedirect(tabId, urlStr, pathPrefix, navCtx);
}

function checkOpenTabsAgainstBlockedRules() {
  chrome.tabs.query({}, (tabs) => {
    if (!tabs || chrome.runtime.lastError) return;

    for (const tab of tabs) {
      if (!tab.url || !tab.id) continue;
      if (isChronosOwnUrl(tab.url)) continue;
      if (maybeBlockProtectedBrowserPage(tab.id, tab.url)) continue;
      const allowedAt = whitelistedUrls.get(tab.url);
      if (
        allowedAt !== undefined &&
        Date.now() - allowedAt >= WHITELIST_RECHECK_MS &&
        matchAnyRule(tab.url, tab.title)
      ) {
        requestServerCheck(tab.id, tab.url, { title: tab.title || "", source: "poll_whitelist" });
      }

      const matched = matchBlockedRule(tab.url, tab.title);
      if (matched) {
        redirectToBlockPage(tab.id, tab.url, matched, "poll:cache");
      } else {
        const breath = matchBreathRule(tab.url, tab.title);
        if (breath) {
          redirectToBreathPage(tab.id, tab.url, breath, "poll:cache_breath");
        } else {
          redirectIfFilteredRoute(tab.id, tab.url, "poll");
        }
      }
    }
  });
}

function isExtensionOrSettingsUrl(urlStr) {
  if (!urlStr) return false;
  const lower = urlStr.toLowerCase();
  return (
    lower.startsWith("chrome://extensions") ||
    lower.startsWith("chrome://settings") ||
    lower.startsWith("edge://extensions") ||
    lower.startsWith("about:addons") ||
    lower.startsWith("about:preferences")
  );
}

let inFlightStatusRefresh = null;

function refreshAntiCheatFromServer(timeoutMs = 350) {
  if (inFlightStatusRefresh) return inFlightStatusRefresh;
  inFlightStatusRefresh = (async () => {
    try {
      const controller = new AbortController();
      const timeoutId = setTimeout(() => controller.abort(), timeoutMs);
      const resp = await chronosFetch(`${CHRONOS_SERVER_URL}/api/status`, {
        signal: controller.signal,
      });
      clearTimeout(timeoutId);
      if (resp.ok) {
        const data = await resp.json();
        antiCheatActive = data.antiCheatActive === true;
        antiCheatMode =
          typeof data.antiCheatMode === "string"
            ? data.antiCheatMode
            : antiCheatActive
              ? "CHALLENGE"
              : "OFF";
        isConnected = true;
        chrome.storage.local.set({ antiCheatActive, antiCheatMode, isConnected: true });
      }
    } catch (_) {}
  })().finally(() => {
    inFlightStatusRefresh = null;
  });
  return inFlightStatusRefresh;
}

function maybeBlockProtectedBrowserPage(tabId, urlStr) {
  // Extension/settings pages are no longer blocked (not even with anti-cheat on): the
  // policy-installed extension cannot be removed, and turning its incognito access off
  // re-locks incognito. Kept as a hook (tests check it exists).
  void tabId;
  void urlStr;
  void antiCheatActive;
  return false;
}

async function ensureProtectedPageCheck(tabId, urlStr) {
  if (!isExtensionOrSettingsUrl(urlStr)) return false;
  await storageHydrated;
  await refreshAntiCheatFromServer(350);
  return maybeBlockProtectedBrowserPage(tabId, urlStr);
}

// Adult filter + SafeSearch are decided by the Chronos daemon (`/api/check`), so a
// change in the app applies on the next navigation without waiting for browser policies.
const serverNavCache = new Map();
const inFlightServerChecks = new Map();
const contentCheckUrlLastAt = new Map();
const CONTENT_CHECK_URL_MIN_INTERVAL_MS = 5000;

function getTabStateForCheck(tabId) {
  if (!chrome.tabs || typeof chrome.tabs.get !== "function" || tabId === undefined || tabId === null || tabId < 0) {
    return Promise.resolve(null);
  }
  return new Promise((resolve) => {
    let settled = false;
    const finish = (tab) => {
      if (settled) return;
      settled = true;
      resolve(tab || null);
    };
    try {
      const maybePromise = chrome.tabs.get(tabId, (tab) => {
        if (chrome.runtime && chrome.runtime.lastError) {
          finish(null);
          return;
        }
        finish(tab);
      });
      if (maybePromise && typeof maybePromise.then === "function") {
        maybePromise.then(finish, () => finish(null));
      }
    } catch (_) {
      finish(null);
    }
  });
}

function normalizeVerdictTabUrl(raw) {
  if (typeof raw !== "string" || !raw) return "";
  try {
    return new URL(raw).href;
  } catch (_) {
    return raw;
  }
}

function withTabOnExpectedUrl(tabId, expectedUrl, onMatch, navCtx = null) {
  const expectedNorm = normalizeVerdictTabUrl(expectedUrl);
  if (!chrome.tabs || typeof chrome.tabs.get !== "function") {
    recordNavTimelineEvent("withTabOnExpectedUrl", navCtx, {
      tabId,
      expectedUrl: expectedNorm,
      actualUrl: null,
      matched: true,
      reason: "no_tabs_api",
    });
    onMatch();
    return;
  }
  let settled = false;
  const handleTab = (tab) => {
    if (settled) return;
    settled = true;
    if (!tab) {
      recordNavTimelineEvent("withTabOnExpectedUrl", navCtx, {
        tabId,
        expectedUrl: expectedNorm,
        actualUrl: null,
        matched: false,
        reason: "no_tab",
      });
      return;
    }
    const currentUrl = tab.pendingUrl || tab.url || "";
    const actualNorm = normalizeVerdictTabUrl(currentUrl);
    if (!currentUrl) {
      recordNavTimelineEvent("withTabOnExpectedUrl", navCtx, {
        tabId,
        expectedUrl: expectedNorm,
        actualUrl: null,
        matched: false,
        reason: "empty_url",
      });
      return;
    }
    const matched = actualNorm === expectedNorm;
    recordNavTimelineEvent("withTabOnExpectedUrl", navCtx, {
      tabId,
      expectedUrl: expectedNorm,
      actualUrl: actualNorm,
      matched,
      reason: matched ? "ok" : "url_mismatch",
    });
    if (!matched) return;
    onMatch();
  };
  try {
    const maybePromise = chrome.tabs.get(tabId, (tab) => {
      if (chrome.runtime && chrome.runtime.lastError) {
        if (!settled) {
          settled = true;
          recordNavTimelineEvent("withTabOnExpectedUrl", navCtx, {
            tabId,
            expectedUrl: expectedNorm,
            actualUrl: null,
            matched: false,
            reason: "lastError",
          });
        }
        return;
      }
      handleTab(tab);
    });
    if (maybePromise && typeof maybePromise.then === "function") {
      maybePromise.then(handleTab, () => {
        if (!settled) {
          settled = true;
          recordNavTimelineEvent("withTabOnExpectedUrl", navCtx, {
            tabId,
            expectedUrl: expectedNorm,
            actualUrl: null,
            matched: false,
            reason: "rejected",
          });
        }
      });
    }
  } catch (_) {}
}

function buildRuleFromServerVerdict(urlStr, data) {
  const host = extractSiteHost(urlStr, "");
  return {
    entityId: data.entityId || "",
    displayName: data.displayName || data.entityId || "",
    targetType: data.targetType || "SITE",
    reason: data.reason || "",
    blockReason: typeof data.blockReason === "string" ? data.blockReason : "",
    pattern: data.pattern || host,
    isBlocked: data.blocked === true,
    remainingSeconds:
      typeof data.remainingSeconds === "number" ? data.remainingSeconds : 0,
    dailyQuotaSeconds:
      typeof data.dailyQuotaSeconds === "number" ? data.dailyQuotaSeconds : 0,
    emergencyTokensRemaining:
      typeof data.emergencyTokensRemaining === "number"
        ? data.emergencyTokensRemaining
        : 0,
    breathSeconds: Number(data.breathSeconds || 0),
    requiresBreath: data.requiresBreath === true,
    breathGraceUntil:
      data.breathGraceUntil !== undefined ? data.breathGraceUntil : null,
  };
}

function updateCachedSitesFromVerdict(urlStr, data) {
  if (!data || !data.entityId) return;
  const nextList = Array.isArray(cachedSites) ? cachedSites.slice() : [];
  const idx = nextList.findIndex((s) => s && s.entityId === data.entityId);
  if (idx >= 0) {
    const existing = nextList[idx];
    nextList[idx] = {
      ...existing,
      displayName: data.displayName || existing.displayName,
      targetType: data.targetType || existing.targetType,
      isBlocked: data.blocked === true,
      blockReason:
        data.blocked === true
          ? typeof data.blockReason === "string"
            ? data.blockReason
            : ""
          : "",
      remainingSeconds:
        typeof data.remainingSeconds === "number"
          ? data.remainingSeconds
          : data.blocked === true
            ? 0
            : existing.remainingSeconds,
      dailyQuotaSeconds:
        typeof data.dailyQuotaSeconds === "number"
          ? data.dailyQuotaSeconds
          : existing.dailyQuotaSeconds,
      emergencyTokensRemaining:
        typeof data.emergencyTokensRemaining === "number"
          ? data.emergencyTokensRemaining
          : existing.emergencyTokensRemaining,
      breathSeconds:
        data.breathSeconds !== undefined
          ? Number(data.breathSeconds || 0)
          : existing.breathSeconds,
      requiresBreath:
        data.requiresBreath !== undefined
          ? data.requiresBreath === true
          : existing.requiresBreath,
      breathGraceUntil:
        data.breathGraceUntil !== undefined
          ? data.breathGraceUntil
          : existing.breathGraceUntil,
    };
  } else if (data.blocked === true || data.requiresBreath === true) {
    const entry = buildRuleFromServerVerdict(urlStr, data);
    if (!entry.pattern) return;
    nextList.push(entry);
  } else {
    return;
  }
  cachedSites = nextList;
  try {
    chrome.storage.local.set({ cachedSites });
  } catch (_) {}
}

function applyServerVerdict(tabId, urlStr, data, source = "verdict", navCtx = null) {
  if (!data || typeof tabId !== "number" || tabId < 0) return false;
  if (!urlStr || isChronosOwnUrl(urlStr)) {
    return false;
  }
  rememberWhitelistVerdict(tabId, urlStr, data.whitelisted === true);
  if (data.whitelisted === true) return false;

  const ctx = navCtx || getOrCreateNavContext(tabId, urlStr, source);
  const verdictPrefix = source ? `${source}:verdict` : "verdict";

  if (data.blocked === true && data.targetType === "ADULT") {
    let host = "";
    try {
      host = new URL(urlStr).hostname;
    } catch (_) {}
    const targetUrl =
      `${CHRONOS_SERVER_URL}/blocked?entity=adult_filter` +
      `&site=${encodeURIComponent(host || "Site")}` +
      `&reason=${encodeURIComponent(data.reason || "Conte\u00fado adulto bloqueado")}` +
      `&url=${encodeURIComponent(urlStr)}`;
    withTabOnExpectedUrl(tabId, urlStr, () => {
      recordNavTimelineEvent("redirect", ctx, {
        path: `${verdictPrefix}:adult`,
        targetUrl,
      });
      try {
        const p = chrome.tabs.update(tabId, { url: targetUrl });
        if (p && typeof p.catch === "function") p.catch(() => {});
      } catch (_) {}
    }, ctx);
    return true;
  }

  if (data.blocked === true) {
    const rule = buildRuleFromServerVerdict(urlStr, data);
    updateCachedSitesFromVerdict(urlStr, data);
    withTabOnExpectedUrl(tabId, urlStr, () => {
      redirectToBlockPage(tabId, urlStr, rule, `${verdictPrefix}:rule`, ctx);
    }, ctx);
    return true;
  }

  const nowSec = Math.floor(Date.now() / 1000);
  const inBreathGrace =
    data.breathGraceUntil !== undefined &&
    data.breathGraceUntil !== null &&
    nowSec < Number(data.breathGraceUntil);
  if (data.requiresBreath === true && Number(data.breathSeconds || 0) > 0 && !inBreathGrace) {
    const rule = buildRuleFromServerVerdict(urlStr, data);
    updateCachedSitesFromVerdict(urlStr, data);
    withTabOnExpectedUrl(tabId, urlStr, () => {
      redirectToBreathPage(tabId, urlStr, rule, `${verdictPrefix}:breath`, ctx);
    }, ctx);
    return true;
  }

  if (
    typeof data.safeSearchRedirect === "string" &&
    data.safeSearchRedirect &&
    data.safeSearchRedirect !== urlStr
  ) {
    if (!canSafeSearchRedirect(tabId, urlStr, ctx, `${verdictPrefix}:safeSearch`)) {
      if (data.entityId) {
        updateCachedSitesFromVerdict(urlStr, data);
      }
      return false;
    }
    withTabOnExpectedUrl(tabId, urlStr, () => {
      recordNavTimelineEvent("redirect", ctx, {
        path: `${verdictPrefix}:safeSearch`,
        targetUrl: data.safeSearchRedirect,
      });
      try {
        const p = chrome.tabs.update(tabId, { url: data.safeSearchRedirect });
        if (p && typeof p.catch === "function") p.catch(() => {});
      } catch (_) {}
    }, ctx);
    return true;
  }

  if (data.entityId) {
    updateCachedSitesFromVerdict(urlStr, data);
  }
  return false;
}

const YOUTUBE_RESTRICT_RULE_ID = 1001;
const YOUTUBE_RESTRICT_DOMAINS = [
  "youtube.com",
  "m.youtube.com",
  "youtubei.googleapis.com",
  "youtube-nocookie.com",
];
let lastYoutubeRestrictEnabled = null;

function syncYoutubeRestrictRule(enabled) {
  const nextEnabled = Boolean(enabled);
  if (lastYoutubeRestrictEnabled === nextEnabled) return;
  const dnr =
    (typeof chrome !== "undefined" && chrome.declarativeNetRequest) ||
    (typeof browser !== "undefined" && browser.declarativeNetRequest);
  if (!dnr || typeof dnr.updateDynamicRules !== "function") return;
  lastYoutubeRestrictEnabled = nextEnabled;
  const addRules = nextEnabled
    ? [
        {
          id: YOUTUBE_RESTRICT_RULE_ID,
          priority: 1,
          action: {
            type: "modifyHeaders",
            requestHeaders: [
              {
                header: "YouTube-Restrict",
                operation: "set",
                value: "Strict",
              },
            ],
          },
          condition: {
            requestDomains: YOUTUBE_RESTRICT_DOMAINS,
            resourceTypes: ["main_frame", "sub_frame", "xmlhttprequest", "other"],
          },
        },
      ]
    : [];
  try {
    const p = dnr.updateDynamicRules({
      removeRuleIds: [YOUTUBE_RESTRICT_RULE_ID],
      addRules,
    });
    if (p && typeof p.catch === "function") p.catch(() => {});
  } catch (_) {}
}

const SAFE_SEARCH_LOOP_WINDOW_MS = 10000;
const SAFE_SEARCH_LOOP_MAX = 2;
const safeSearchRedirectHistory = new Map();

function getSafeSearchBaseUrl(urlStr) {
  try {
    const u = new URL(urlStr);
    u.searchParams.delete("safe");
    u.searchParams.delete("adlt");
    u.searchParams.delete("kp");
    u.searchParams.delete("vm");
    return u.toString();
  } catch (_) {
    return String(urlStr || "");
  }
}

function canSafeSearchRedirect(tabId, urlStr, ctx, source) {
  const now = Date.now();
  const baseUrl = getSafeSearchBaseUrl(urlStr);
  const key = `${tabId}|${baseUrl}`;
  const prev = safeSearchRedirectHistory.get(key) || [];
  const recent = prev.filter((ts) => now - ts < SAFE_SEARCH_LOOP_WINDOW_MS);
  if (recent.length >= SAFE_SEARCH_LOOP_MAX) {
    safeSearchRedirectHistory.set(key, recent);
    recordNavTimelineEvent("safe_search_loop_guard", ctx, {
      path: `${source}:safeSearchLoopGuard`,
      baseUrl,
      count: recent.length,
    });
    return false;
  }
  recent.push(now);
  safeSearchRedirectHistory.set(key, recent);
  if (safeSearchRedirectHistory.size > 200) {
    for (const [k, list] of safeSearchRedirectHistory) {
      if (!list.length || now - list[list.length - 1] >= SAFE_SEARCH_LOOP_WINDOW_MS) {
        safeSearchRedirectHistory.delete(k);
      }
    }
  }
  return true;
}

function computeSafeSearchRedirect(urlStr) {
  let u;
  try {
    u = new URL(urlStr);
  } catch (_) {
    return null;
  }
  const host = (u.hostname || "").toLowerCase().replace(/^www\./, "").replace(/\.+$/, "");
  let param = "";
  let val = "";
  if (/(?:^|\.)google\.(?:com?\.)?[a-z]{2,3}$/.test(host) && u.pathname.includes("/search")) {
    param = "safe";
    val = "active";
  } else if (hostMatchesDomain(host, "bing.com") && u.pathname.includes("/search")) {
    param = "adlt";
    val = "strict";
  } else if (hostMatchesDomain(host, "duckduckgo.com") && (u.search.includes("q=") || u.pathname.includes("/html"))) {
    param = "kp";
    val = "1";
  } else if (hostMatchesDomain(host, "yahoo.com") && u.pathname.includes("/search")) {
    param = "vm";
    val = "r";
  } else {
    return null;
  }

  if (u.searchParams.get(param) === val) {
    return null;
  }
  u.searchParams.set(param, val);
  return u.toString();
}

function getChronosPageTargetUrl(pageUrl) {
  if (!isChronosBlockedPageUrl(pageUrl) && !isExtensionBreathUrl(pageUrl)) {
    return null;
  }
  try {
    const parsed = new URL(pageUrl);
    return parsed.searchParams.get("url") || null;
  } catch (_) {
    return null;
  }
}

function shouldSkipCheckForChronosTab(tabUrl, checkedUrl, source) {
  if (source === "onBeforeNavigate") return false;
  if (!tabUrl || !checkedUrl) return false;
  const targetUrl = getChronosPageTargetUrl(tabUrl);
  return targetUrl !== null && targetUrl === checkedUrl;
}

function requestServerCheck(tabId, urlStr, options = {}) {
  if (!urlStr || !/^https?:/i.test(urlStr) || isChronosOwnUrl(urlStr)) {
    return Promise.resolve(null);
  }
  const source = options.source || "nav";
  const senderTab = options.senderTab || null;
  const requireActiveTab = !!options.requireActiveTab;

  if (senderTab) {
    if (requireActiveTab && senderTab.active === false) {
      return Promise.resolve(null);
    }
    const senderTabUrl = senderTab.pendingUrl || senderTab.url || "";
    if (shouldSkipCheckForChronosTab(senderTabUrl, urlStr, source)) {
      return Promise.resolve(null);
    }
  }

  const key = `${tabId}|${urlStr}`;
  if (inFlightServerChecks.has(key)) {
    return inFlightServerChecks.get(key);
  }

  if (source === "content_check_url") {
    const now = Date.now();
    const last = contentCheckUrlLastAt.get(tabId);
    if (last && now - last < CONTENT_CHECK_URL_MIN_INTERVAL_MS) {
      return Promise.resolve(null);
    }
  }

  const ctx = options.navCtx || getOrCreateNavContext(tabId, urlStr, source);
  const promise = (async () => {
    const tab = await getTabStateForCheck(tabId);
    if (tab) {
      const tabCurrentUrl = tab.pendingUrl || tab.url || "";
      if (shouldSkipCheckForChronosTab(tabCurrentUrl, urlStr, source)) {
        return null;
      }
      if (requireActiveTab && tab.active === false) {
        return null;
      }
    }
    if (source === "content_check_url") {
      const checkNow = Date.now();
      const last = contentCheckUrlLastAt.get(tabId);
      if (last && checkNow - last < CONTENT_CHECK_URL_MIN_INTERVAL_MS) {
        return null;
      }
      contentCheckUrlLastAt.set(tabId, checkNow);
    }
    const checkUrl = `${CHRONOS_SERVER_URL}/api/check?url=${encodeURIComponent(
      urlStr
    )}&title=${encodeURIComponent(options.title || "")}&focused=${options.focused ? 1 : 0}`;
    const r = await chronosFetch(checkUrl, { navCtx: ctx });
    const data = r && r.ok ? await r.json() : null;
    recordNavTimelineEvent("verdict_received", ctx, {
      source,
      blocked: !!(data && data.blocked),
      requiresBreath: !!(data && data.requiresBreath),
      whitelisted: !!(data && data.whitelisted),
      targetType: (data && data.targetType) || null,
      entityId: (data && data.entityId) || null,
      safeSearchRedirect: !!(data && data.safeSearchRedirect),
    });
    applyServerVerdict(tabId, urlStr, data, source, ctx);
    return data;
  })()
    .catch(() => null)
    .finally(() => {
      if (inFlightServerChecks.get(key) === promise) {
        inFlightServerChecks.delete(key);
      }
    });
  inFlightServerChecks.set(key, promise);
  return promise;
}

function checkServerNavigation(tabId, urlStr, source = "nav", navCtx = null) {
  if (!urlStr || !/^https?:/i.test(urlStr) || isChronosOwnUrl(urlStr)) return Promise.resolve(null);
  const key = `${tabId}|${urlStr}`;
  if (inFlightServerChecks.has(key)) {
    return inFlightServerChecks.get(key);
  }
  const now = Date.now();
  const last = serverNavCache.get(key);
  if (last && now - last < 2000) return Promise.resolve(null);
  serverNavCache.set(key, now);
  if (serverNavCache.size > 200) {
    for (const [k, t] of serverNavCache) if (now - t > 2000) serverNavCache.delete(k);
  }
  return requestServerCheck(tabId, urlStr, {
    title: "",
    focused: false,
    source,
    navCtx,
  });
}

function runNavigationEnforcement(tabId, urlStr, titleStr, onAllowed, source = "unknown", navCtx = null) {
  if (isChronosOwnUrl(urlStr)) {
    if (typeof onAllowed === "function") onAllowed();
    return;
  }
  const ctx = navCtx || getOrCreateNavContext(tabId, urlStr, source);
  if (source !== "onBeforeNavigate") {
    recordNavTimelineEvent(source, ctx, { path: source });
  }
  if (cachedAdultFilter && cachedAdultFilter.safeSearch) {
    const safeUrl = computeSafeSearchRedirect(urlStr);
    if (safeUrl && safeUrl !== urlStr && canSafeSearchRedirect(tabId, urlStr, ctx, source)) {
      recordNavTimelineEvent("redirect", ctx, { path: `${source}:safeSearch`, targetUrl: safeUrl });
      try {
        const p = chrome.tabs.update(tabId, { url: safeUrl });
        if (p && typeof p.catch === "function") p.catch(() => {});
      } catch (_) {}
      return;
    }
  }

  checkServerNavigation(tabId, urlStr, source, ctx);
  const matched = matchBlockedRule(urlStr, titleStr);
  if (matched) {
    redirectToBlockPage(tabId, urlStr, matched, `${source}:cache`, ctx);
    return;
  }
  const breath = matchBreathRule(urlStr, titleStr);
  if (breath) {
    redirectToBreathPage(tabId, urlStr, breath, `${source}:cache_breath`, ctx);
    return;
  }
  const filtered = redirectIfFilteredRoute(tabId, urlStr, source, ctx);
  if (!filtered && typeof onAllowed === "function") {
    onAllowed();
  }
}

chrome.webNavigation.onBeforeNavigate.addListener((details) => {
  if (details.frameId !== 0) return;
  injectedCssByTab.delete(details.tabId);
  try {
    cssStorage.remove([`chronos_tab_css_${details.tabId}`]);
  } catch (_) {}
  if (isChronosOwnUrl(details.url)) return;

  if (isExtensionOrSettingsUrl(details.url)) {
    ensureProtectedPageCheck(details.tabId, details.url);
    return;
  }

  const navCtx = beginNavContext(details.tabId, details.url, "onBeforeNavigate");
  recordNavTimelineEvent("onBeforeNavigate", navCtx);

  if (!isStorageHydrated) {
    storageHydrated.then(() =>
      runNavigationEnforcement(details.tabId, details.url, "", undefined, "onBeforeNavigate", navCtx)
    );
    return;
  }
  runNavigationEnforcement(details.tabId, details.url, "", undefined, "onBeforeNavigate", navCtx);
});

if (chrome.webNavigation.onHistoryStateUpdated) {
  chrome.webNavigation.onHistoryStateUpdated.addListener((details) => {
    if (details.frameId !== 0) return;
    if (isChronosOwnUrl(details.url)) return;

    syncWithChronos();
    const afterAllowed = () => {
      chrome.tabs
        .sendMessage(details.tabId, {
          type: "FOCUS_ROUTE_CHANGED",
          url: details.url,
        })
        .catch(() => {});
    };
    const navCtx = beginNavContext(details.tabId, details.url, "onHistoryStateUpdated");
    if (!isStorageHydrated) {
      storageHydrated.then(() => {
        runNavigationEnforcement(details.tabId, details.url, "", afterAllowed, "onHistoryStateUpdated", navCtx);
        updateBadge();
      });
      return;
    }
    runNavigationEnforcement(details.tabId, details.url, "", afterAllowed, "onHistoryStateUpdated", navCtx);
    updateBadge();
  });
}

chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (
    changeInfo.url &&
    !isChronosOwnUrl(changeInfo.url)
  ) {
    if (isExtensionOrSettingsUrl(changeInfo.url)) {
      ensureProtectedPageCheck(tabId, changeInfo.url);
      syncWithChronos();
      updateBadge();
      return;
    }
    syncWithChronos();
    const afterAllowed = () => syncCssToTab(tab);
    const navCtx = getOrCreateNavContext(tabId, changeInfo.url, "onUpdated");
    if (!isStorageHydrated) {
      storageHydrated.then(() => {
        runNavigationEnforcement(tabId, changeInfo.url, tab.title, afterAllowed, "onUpdated", navCtx);
        updateBadge();
      });
      return;
    }
    runNavigationEnforcement(tabId, changeInfo.url, tab.title, afterAllowed, "onUpdated", navCtx);
  } else if (changeInfo.url) {
    if (!tab || tab.active) {
      syncWithChronos();
    }
  } else if (changeInfo.status === "loading" && tab && (tab.url || tab.pendingUrl)) {
    if (tab.active && isInternalBrowserUrl(tab.url || tab.pendingUrl)) {
      syncWithChronos();
    }
    syncCssToTab(tab);
  }
  updateBadge();
});

chrome.tabs.onActivated.addListener(() => {
  syncWithChronos();
  updateBadge();
});

if (chrome.windows && chrome.windows.onFocusChanged) {
  chrome.windows.onFocusChanged.addListener(() => {
    syncWithChronos();
    updateBadge();
  });
}

if (chrome.tabs.onRemoved) {
  chrome.tabs.onRemoved.addListener((tabId) => {
    injectedCssByTab.delete(tabId);
    contentCheckUrlLastAt.delete(tabId);
    chronosFetch(`${CHRONOS_SERVER_URL}/api/tab_closed?tabId=${tabId}`).catch(() => {});
    setTimeout(syncWithChronos, 100);
  });
}

if (chrome.windows && chrome.windows.onRemoved) {
  chrome.windows.onRemoved.addListener((windowId) => {
    chronosFetch(`${CHRONOS_SERVER_URL}/api/tab_closed?windowId=${windowId}`).catch(() => {});
    setTimeout(syncWithChronos, 100);
  });
}

// ---------------------------------------------------------------------------
// Local image AI: queue (2 at a time), cache by URL, 8 s timeout. Chrome runs the
// model in an offscreen document; Firefox (MV2) loads it into this background page.
const nsfwCache = new Map();
const NSFW_CACHE_MAX = 3000;
const nsfwQueue = [];
let nsfwActive = 0;
let offscreenCreating = null;
let firefoxClassifierLoading = null;

async function ensureOffscreenClassifier() {
  if (chrome.offscreen.hasDocument && (await chrome.offscreen.hasDocument())) return;
  if (!offscreenCreating) {
    offscreenCreating = chrome.offscreen
      .createDocument({
        url: "classifier.html",
        reasons: ["BLOBS", "LOCAL_STORAGE", "WORKERS"],
        justification: "Classificar imagens localmente para o filtro de conteúdo adulto.",
      })
      .catch((e) => {
        if (!String(e && e.message).includes("single offscreen")) throw e;
      })
      .finally(() => {
        offscreenCreating = null;
      });
  }
  await offscreenCreating;
}

function loadScriptInBackground(src) {
  return new Promise((resolve, reject) => {
    const el = document.createElement("script");
    el.src = src;
    el.onload = resolve;
    el.onerror = reject;
    document.head.appendChild(el);
  });
}

async function ensureFirefoxClassifier() {
  if (globalThis.ChronosNsfwClassifier) return;
  if (!firefoxClassifierLoading) {
    firefoxClassifierLoading = (async () => {
      await loadScriptInBackground("vendor/tf.min.js");
      await loadScriptInBackground("nsfw_classifier.js");
    })().catch((e) => {
      firefoxClassifierLoading = null;
      throw e;
    });
  }
  await firefoxClassifierLoading;
}

async function classifyImageRaw(url) {
  if (chrome.offscreen && chrome.offscreen.createDocument) {
    await ensureOffscreenClassifier();
    return chrome.runtime.sendMessage({ type: "NSFW_CLASSIFY_OFFSCREEN", url });
  }
  await ensureFirefoxClassifier();
  try {
    return { ok: true, probs: await globalThis.ChronosNsfwClassifier.classifyUrl(url) };
  } catch (e) {
    return { ok: false, error: String((e && e.message) || e) };
  }
}

// Diagnostics for the image AI (journal of the Chronos daemon), at most every 20 s.
const nsfwStats = { requests: 0, classified: 0, nsfw: 0, errors: 0, lastError: "", lastProbs: null };
let nsfwDiagAt = 0;
function nsfwDiag(force) {
  const now = Date.now();
  if (!force && now - nsfwDiagAt < 20000) return;
  nsfwDiagAt = now;
  getReporterId()
    .then((rep) =>
      chronosFetch(
        `${CHRONOS_SERVER_URL}/api/ext/diag?reporter=${encodeURIComponent(rep)}&msg=${encodeURIComponent(
          "image-ai " + (chrome.offscreen ? "chrome" : "firefox") + " v" + chrome.runtime.getManifest().version + " " + JSON.stringify(nsfwStats)
        )}`
      )
    )
    .catch(() => {});
}

function classifyImageWithTimeout(url) {
  return Promise.race([
    classifyImageRaw(url)
      .then((r) => r || { ok: false, error: "sem resposta do classificador" })
      .catch((e) => ({ ok: false, error: "raw: " + String((e && e.message) || e) })),
    new Promise((resolve) => setTimeout(() => resolve({ ok: false, timeout: true }), 8000)),
  ]);
}

function pumpNsfwQueue() {
  while (nsfwActive < 2 && nsfwQueue.length) {
    const job = nsfwQueue.shift();
    nsfwActive += 1;
    classifyImageWithTimeout(job.url)
      .then(job.resolve)
      .finally(() => {
        nsfwActive -= 1;
        pumpNsfwQueue();
      });
  }
}

function classifyImageCached(url) {
  if (!url || !/^(https?:|data:image\/)/i.test(url)) return Promise.resolve({ nsfw: false, skipped: true });
  if (nsfwCache.has(url)) return Promise.resolve(nsfwCache.get(url));
  return new Promise((resolve) => {
    nsfwQueue.push({ url, resolve });
    pumpNsfwQueue();
  }).then((res) => {
    nsfwStats.requests += 1;
    if (res && res.ok) {
      nsfwStats.classified += 1;
      nsfwStats.lastProbs = res.probs;
    } else {
      nsfwStats.errors += 1;
      nsfwStats.lastError = String((res && (res.error || (res.timeout ? "timeout" : ""))) || "no response").slice(0, 200);
    }
    const verdict =
      res && res.ok
        ? { nsfw: core.isNsfwVerdict(res.probs), probs: res.probs }
        : { nsfw: false, skipped: true };
    if (verdict.nsfw) nsfwStats.nsfw += 1;
    nsfwDiag(nsfwStats.requests === 1 || nsfwStats.errors === 1);
    if (res && res.ok) {
      nsfwCache.set(url, verdict);
      if (nsfwCache.size > NSFW_CACHE_MAX) nsfwCache.delete(nsfwCache.keys().next().value);
    }
    return verdict;
  });
}

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (msg.type === "BLOCK_ADULT_PAGE") {
    const tabId = sender && sender.tab ? sender.tab.id : -1;
    if (msg.url && /^https?:/i.test(msg.url)) {
      const ctx = getOrCreateNavContext(tabId, msg.url, "content_adult");
      chronosFetch(
        `${CHRONOS_SERVER_URL}/api/adult/log?url=${encodeURIComponent(msg.url)}&kind=${encodeURIComponent(msg.kind || "")}`,
        { navCtx: ctx }
      ).catch(() => {});
      applyServerVerdict(tabId, msg.url, { blocked: true, targetType: "ADULT", reason: msg.reason || "" }, "content_adult", ctx);
    }
    return false;
  }
  if (msg.type === "IMAGE_AI_PAGE_STATE") {
    nsfwStats.page = msg.state;
    nsfwDiag(false);
    return false;
  }
  if (msg.type === "CLASSIFY_IMAGE") {
    classifyImageCached(msg.url).then(sendResponse);
    return true;
  }
  if (msg.type === "CHECK_URL") {
    if (msg.url && msg.url.startsWith("http") && !isChronosLocalUrl(msg.url)) {
      const senderTabId = sender && sender.tab ? sender.tab.id : -1;
      requestServerCheck(senderTabId, msg.url, {
        title: msg.title || "",
        focused: msg.focused !== false,
        source: "content_check_url",
        senderTab: sender && sender.tab ? sender.tab : null,
        requireActiveTab: true,
      });
    }
    storageHydrated.then(() => {
      const anyRule = matchAnyRule(msg.url, msg.title);
      const blockedRule = matchBlockedRule(msg.url, msg.title);
      const breathRule = !blockedRule ? matchBreathRule(msg.url, msg.title) : null;
      if (breathRule && sender && sender.tab) {
        // Only the extension may open breath.html: when the page navigates there itself the
        // browser shows chrome-extension://invalid (it is not web accessible, on purpose).
        const tabId = sender.tab.id;
        const ctx = getOrCreateNavContext(tabId, msg.url, "content_breath");
        withTabOnExpectedUrl(tabId, msg.url, () => {
          redirectToBreathPage(tabId, msg.url, breathRule, "content:cache_breath", ctx);
        }, ctx);
      }
      sendResponse({
        blocked: !!blockedRule,
        requiresBreath: !!breathRule,
        rule: blockedRule || anyRule,
        matched: !!anyRule,
        focusFilters: cachedFocusFilters || DEFAULT_FOCUS_FILTERS,
        tagDisplayMap: cachedTagDisplayMap,
        primaryLanguage: cachedPrimaryLanguage,
        serverUrl: CHRONOS_SERVER_URL,
        revision: filterRevision,
        adultFilter: cachedAdultFilter,
        quotaNotice: cachedQuotaNotice,
      });
    });
    return true;
  } else if (msg.type === "CHRONOS_BREATH_START") {
    const entityId = String(msg.entityId || "").trim();
    const entity = String(msg.entity || entityId).trim();
    if (!entityId) {
      sendResponse({ success: false });
      return false;
    }
    chronosFetch(`${CHRONOS_SERVER_URL}/api/breath/start`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ entityId, entity }),
    })
      .then((r) => (r.ok ? r.json() : { success: false }))
      .then((data) => sendResponse({ success: !!(data && data.success) }))
      .catch(() => sendResponse({ success: false }));
    return true;
  } else if (msg.type === "CHRONOS_BREATH_COMPLETE") {
    const entityId = String(msg.entityId || "").trim();
    const entity = String(msg.entity || entityId).trim();
    // Second tab of the same rule: the first one already earned the grace window (the server
    // closes the breath when it grants it, so asking again would fail).
    const opened = (cachedSites || []).find((s) => s && s.entityId === entityId);
    const activeGrace = Number((opened && opened.breathGraceUntil) || 0);
    if (activeGrace > Math.floor(Date.now() / 1000)) {
      sendResponse({ success: true, graceUntil: activeGrace });
      return false;
    }
    chronosFetch(`${CHRONOS_SERVER_URL}/api/breath/complete`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ entityId, entity }),
    })
      .then((r) => (r.ok ? r.json() : { success: false }))
      .then((data) => {
        if (!data || !data.success || !data.graceUntil) {
          sendResponse({ success: false, message: (data && data.message) || "" });
          return;
        }
        const graceUntil = Number(data.graceUntil);
        breathGrantSeq += 1;
        breathGrants.set(entityId, { graceUntil, seq: breathGrantSeq });
        cachedSites = (cachedSites || []).map((s) =>
          s.entityId === entityId
            ? Object.assign({}, s, { breathGraceUntil: graceUntil })
            : s
        );
        chrome.storage.local.set({ cachedSites });
        sendResponse({ success: true, graceUntil });
      })
      .catch(() => sendResponse({ success: false }));
    return true;
  } else if (msg.type === "CHRONOS_BREATH_GIVE_UP") {
    const entityId = String(msg.entityId || "").trim();
    const entity = String(msg.entity || entityId).trim();
    chronosFetch(`${CHRONOS_SERVER_URL}/api/breath/give-up`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ entityId, entity }),
    })
      .then(() => sendResponse({ success: true }))
      .catch(() => sendResponse({ success: false }));
    return true;
  } else if (msg.type === "GET_STATUS") {
    storageHydrated.then(() => {
      sendResponse({
        isConnected,
        authRequired,
        hasApiToken: !!apiToken,
        apiToken,
        primaryLanguage: cachedPrimaryLanguage,
        antiCheatActive,
        antiCheatMode,
        sites: cachedSites,
        focusFilters: cachedFocusFilters || DEFAULT_FOCUS_FILTERS,
        tagDisplayMap: cachedTagDisplayMap,
        revision: filterRevision,
        quotaNotice: cachedQuotaNotice,
        serverUrl: CHRONOS_SERVER_URL,
      });
    });
    return true;
  } else if (msg.type === "SET_API_TOKEN") {
    const nextToken = String(msg.token || "").trim();
    apiToken = nextToken;
    authRequired = false;
    chrome.storage.local.set({ chronosApiToken: nextToken, authRequired: false }, () => {
      if (sseAbortController) {
        try {
          sseAbortController.abort();
        } catch (_) {}
      }
      sseRunning = false;
      syncWithChronos().then(() => {
        startSseStream();
        sendResponse({
          success: isConnected && !authRequired,
          isConnected,
          authRequired,
          hasApiToken: !!apiToken,
        });
      });
    });
    return true;
  } else if (msg.type === "GET_FOCUS_FILTERS") {
    storageHydrated.then(() => {
      if (cachedFocusFilters) {
        sendResponse({
          filters: cachedFocusFilters,
          tagDisplayMap: cachedTagDisplayMap,
          primaryLanguage: cachedPrimaryLanguage,
          antiCheatActive,
          antiCheatMode,
          revision: filterRevision,
        });
        return;
      }
      chronosFetch(`${CHRONOS_SERVER_URL}/api/focus-filters`)
        .then((r) => r.json())
        .then((resData) => {
          if (resData && typeof resData.antiCheatActive === "boolean") {
            antiCheatActive = resData.antiCheatActive;
          }
          if (resData && typeof resData.antiCheatMode === "string" && resData.antiCheatMode) {
            antiCheatMode = resData.antiCheatMode;
          }
          if (resData && resData.focusFilters) {
            cachedFocusFilters = resData.focusFilters;
            if (resData.tagDisplayMap) cachedTagDisplayMap = resData.tagDisplayMap;
            if (resData.primaryLanguage) cachedPrimaryLanguage = resData.primaryLanguage;
            filterRevision += 1;
            chrome.storage.local.set({
              antiCheatActive,
              antiCheatMode,
              focusFilters: cachedFocusFilters,
              tagDisplayMap: cachedTagDisplayMap,
              primaryLanguage: cachedPrimaryLanguage,
              filterRevision,
            });
          }
          sendResponse({
            filters: cachedFocusFilters || DEFAULT_FOCUS_FILTERS,
            tagDisplayMap: cachedTagDisplayMap,
            primaryLanguage: cachedPrimaryLanguage,
            antiCheatActive,
            antiCheatMode,
            revision: filterRevision,
            quotaNotice: cachedQuotaNotice,
          });
        })
        .catch(() => {
          sendResponse({
            filters: cachedFocusFilters || DEFAULT_FOCUS_FILTERS,
            tagDisplayMap: cachedTagDisplayMap,
            primaryLanguage: cachedPrimaryLanguage,
            antiCheatActive,
            antiCheatMode,
            revision: filterRevision,
            quotaNotice: cachedQuotaNotice,
          });
        });
    });
    return true;
  } else if (msg.type === "SET_FOCUS_FILTERS") {
    chronosFetch(`${CHRONOS_SERVER_URL}/api/focus-filters`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(msg.filters || {}),
    })
      .then(async (r) => {
        let resData = {};
        try {
          resData = await r.json();
        } catch (_) {}
        const ok = r.ok && resData && resData.success !== false;
        const acLocked = !!(resData && resData.antiCheatLocked) || r.status === 403;
        const prevAcActive = antiCheatActive;
        if (resData && typeof resData.antiCheatActive === "boolean") {
          antiCheatActive = resData.antiCheatActive;
        } else if (acLocked) {
          antiCheatActive = true;
        }
        if (resData && typeof resData.antiCheatMode === "string" && resData.antiCheatMode) {
          antiCheatMode = resData.antiCheatMode;
        }
        if (resData && resData.tagDisplayMap && typeof resData.tagDisplayMap === "object") {
          cachedTagDisplayMap = resData.tagDisplayMap;
        }
        if (resData && typeof resData.primaryLanguage === "string" && resData.primaryLanguage) {
          cachedPrimaryLanguage = resData.primaryLanguage;
        }
        if (resData && resData.focusFilters) {
          cachedFocusFilters = resData.focusFilters;
          filterRevision += 1;
          chrome.storage.local.set({
            antiCheatActive,
            antiCheatMode,
            focusFilters: cachedFocusFilters,
            tagDisplayMap: cachedTagDisplayMap,
            primaryLanguage: cachedPrimaryLanguage,
            filterRevision,
          });
          broadcastFocusFilters(cachedFocusFilters);
          broadcastStatePush();
          checkOpenTabsAgainstBlockedRules();
        } else if (prevAcActive !== antiCheatActive) {
          chrome.storage.local.set({ antiCheatActive, antiCheatMode });
          broadcastFocusFilters(cachedFocusFilters || DEFAULT_FOCUS_FILTERS);
          broadcastStatePush();
        }
        sendResponse({
          success: ok,
          isConnected: true,
          antiCheatActive,
          antiCheatLocked: acLocked,
          message: (resData && (resData.message || resData.error)) || "",
          filters: cachedFocusFilters || DEFAULT_FOCUS_FILTERS,
          tagDisplayMap: cachedTagDisplayMap,
          primaryLanguage: cachedPrimaryLanguage,
          revision: filterRevision,
        });
      })
      .catch((err) => {
        sendResponse({ success: false, isConnected: false, error: err.toString() });
      });
    return true;
  } else if (msg.type === "RESOLVE_LAUNCHER_ITEMS") {
    chronosFetch(`${CHRONOS_SERVER_URL}/api/launchers/resolve`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      keepalive: !!msg.keepalive,
      body: JSON.stringify({ items: Array.isArray(msg.items) ? msg.items : [] }),
    })
      .then((r) => (r.ok ? r.json() : { success: false, results: [] }))
      .then((resData) => sendResponse(resData || { success: false, results: [] }))
      .catch(() => sendResponse({ success: false, results: [] }));
    return true;
  } else if (msg.type === "GET_YT_TYPES") {
    chronosFetch(`${CHRONOS_SERVER_URL}/api/youtube/types`)
      .then((r) => (r.ok ? r.json() : { success: false, types: [], whitelistTypes: [] }))
      .then((resData) => sendResponse(resData))
      .catch(() => sendResponse({ success: false, types: [], whitelistTypes: [] }));
    return true;
  } else if (msg.type === "CLASSIFY_YT_VIDEOS") {
    chronosFetch(`${CHRONOS_SERVER_URL}/api/youtube/classify`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ items: Array.isArray(msg.items) ? msg.items : [] }),
    })
      .then((r) => (r.ok ? r.json() : { success: false, results: [] }))
      .then((resData) => sendResponse(resData || { success: false, results: [] }))
      .catch(() => sendResponse({ success: false, results: [] }));
    return true;
  } else if (msg.type === "GET_POPULAR_STEAM_TAGS") {
    const langParam = msg.lang ? `?lang=${encodeURIComponent(msg.lang)}` : "";
    chronosFetch(`${CHRONOS_SERVER_URL}/api/launchers/tags${langParam}`)
      .then((r) => r.json())
      .then((resData) => sendResponse(resData || { tags: [] }))
      .catch(() => sendResponse({ tags: [] }));
    return true;
  } else if (msg.type === "SEARCH_STEAM_AUTOCOMPLETE") {
    const kind = msg.kind === "game" ? "game" : "tag";
    const q = encodeURIComponent(msg.query || "");
    const lang = msg.lang ? `&lang=${encodeURIComponent(msg.lang)}` : "";
    chronosFetch(`${CHRONOS_SERVER_URL}/api/launchers/autocomplete?kind=${kind}&q=${q}${lang}`)
      .then((r) => r.json())
      .then((resData) => sendResponse(resData || { success: false, results: [] }))
      .catch(() => sendResponse({ success: false, results: [] }));
    return true;
  } else if (msg.type === "SET_PRIMARY_LANGUAGE") {
    chronosFetch(`${CHRONOS_SERVER_URL}/api/language`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ primaryLanguage: msg.lang || "pt-BR" }),
    })
      .then((r) => r.json())
      .then(async (resData) => {
        if (resData && resData.primaryLanguage) {
          cachedPrimaryLanguage = resData.primaryLanguage;
        }
        await syncWithChronos();
        sendResponse({
          success: !!(resData && resData.success !== false),
          primaryLanguage: cachedPrimaryLanguage,
          tagDisplayMap: cachedTagDisplayMap,
        });
      })
      .catch((err) => sendResponse({ success: false, error: err.toString() }));
    return true;
  } else if (msg.type === "FORCE_SYNC") {
    syncWithChronos().then(() => {
      sendResponse({
        isConnected,
        authRequired,
        hasApiToken: !!apiToken,
        apiToken,
        antiCheatActive,
        antiCheatMode,
        sites: cachedSites,
        focusFilters: cachedFocusFilters,
        tagDisplayMap: cachedTagDisplayMap,
        primaryLanguage: cachedPrimaryLanguage,
      });
    });
    return true;
  }
  return true;
});

function compareDottedVersions(a, b) {
  const pa = String(a || "").split(".").map((n) => parseInt(n, 10) || 0);
  const pb = String(b || "").split(".").map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] || 0) - (pb[i] || 0);
    if (d !== 0) return d > 0 ? 1 : -1;
  }
  return 0;
}

// Self-update. Chrome throttles runtime.requestUpdateCheck with a growing backoff every
// time it finds nothing, so blind periodic checks made real updates wait for hours.
// Now we only ask when Chronos announces a newer version (or "update now" is pressed),
// at most every 30 s (persisted across service-worker restarts), and wait 1 min after
// a "throttled" answer. Chrome's own polling is also shortened by the app via
// --extensions-update-frequency in the browser flags file.
let lastExtUpdateNonce = null;
const EXT_UPDATE_MIN_INTERVAL_MS = 30 * 1000;
const EXT_UPDATE_THROTTLED_RETRY_MS = 60 * 1000;

function extDiag(msg) {
  getReporterId()
    .then((rep) =>
      chronosFetch(`${CHRONOS_SERVER_URL}/api/ext/diag?reporter=${encodeURIComponent(rep)}&msg=${encodeURIComponent(msg)}`)
    )
    .catch(() => {});
}

async function maybeUpdateExtension(info) {
  if (!info || typeof info !== "object") return;
  const nonce = String(info.requestNonce || "");
  const forced = lastExtUpdateNonce !== null && nonce && nonce !== lastExtUpdateNonce;
  lastExtUpdateNonce = nonce;
  const current = chrome.runtime.getManifest().version;
  const newer = info.latestVersion && compareDottedVersions(info.latestVersion, current) > 0;
  if (!forced && !(newer && info.autoUpdate !== false)) return;
  let st = {};
  try {
    st = await chrome.storage.local.get(["extUpdateLastAskMs", "extUpdateRetryAtMs"]);
  } catch (_) {}
  const now = Date.now();
  if (!forced && now - (st.extUpdateLastAskMs || 0) < EXT_UPDATE_MIN_INTERVAL_MS) return;
  if (!forced && now < (st.extUpdateRetryAtMs || 0)) return;
  try {
    await chrome.storage.local.set({ extUpdateLastAskMs: now });
  } catch (_) {}
  checkForExtensionUpdate(info.latestVersion || "");
}

function checkForExtensionUpdate(target) {
  if (!chrome.runtime || !chrome.runtime.requestUpdateCheck) return;
  try {
    chrome.runtime.requestUpdateCheck((result, details) => {
      const err = chrome.runtime.lastError;
      const status = (result && typeof result === "object" ? result.status : result) || (err ? "error" : "unknown");
      if (status === "throttled") {
        chrome.storage.local.set({ extUpdateRetryAtMs: Date.now() + EXT_UPDATE_THROTTLED_RETRY_MS }).catch(() => {});
      }
      extDiag(
        `update-check v${chrome.runtime.getManifest().version} -> ${target}: ${status}` +
          (err ? ` (${err.message})` : "") +
          (details && details.version ? ` found ${details.version}` : "")
      );
    });
  } catch (_) {}
}
if (chrome.runtime && chrome.runtime.onUpdateAvailable) {
  chrome.runtime.onUpdateAvailable.addListener(() => {
    try {
      chrome.runtime.reload();
    } catch (_) {}
  });
}

chrome.alarms.create("chronos_sync", { periodInMinutes: 0.1 });
if (chrome.alarms.clear) chrome.alarms.clear("chronos_update_check");
chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === "chronos_sync") {
    syncWithChronos();
    flushNavTimeline();
  }
});

setInterval(updateBadge, 1000);
syncWithChronos();
