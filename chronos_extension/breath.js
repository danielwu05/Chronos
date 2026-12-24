(function (globalScope) {
  const STRINGS = {
    pt: {
      badge: "RESPIRO",
      question: (name) => `Ainda quer abrir ${name}?`,
      subtitle: "Janela de graça de 10 min após abrir.",
      giveUp: "Desistir",
      open: "Abrir",
      completeFailed: "Não foi possível concluir o respiro. Tente novamente.",
    },
    en: {
      badge: "BREATH",
      question: (name) => `Still want to open ${name}?`,
      subtitle: "10-minute grace window after opening.",
      giveUp: "Give up",
      open: "Open",
      completeFailed: "Could not complete breath check. Please try again.",
    },
    zh: {
      badge: "缓冲",
      question: (name) => `仍要打开 ${name} 吗？`,
      subtitle: "打开后享有 10 分钟宽限期。",
      giveUp: "放弃",
      open: "打开",
      completeFailed: "无法完成缓冲确认，请重试。",
    },
    zh_Hant: {
      badge: "緩衝",
      question: (name) => `仍要開啟 ${name} 嗎？`,
      subtitle: "開啟後享有 10 分鐘寬限期。",
      giveUp: "放棄",
      open: "開啟",
      completeFailed: "無法完成緩衝確認，請重試。",
    },
  };

  function resolveStrings(lang) {
    const raw = String(lang || "pt").trim().toLowerCase();
    if (raw.startsWith("zh")) {
      if (raw.includes("hant") || raw.includes("tw") || raw.includes("hk")) {
        return STRINGS.zh_Hant;
      }
      return STRINGS.zh;
    }
    if (raw.startsWith("en")) return STRINGS.en;
    return STRINGS.pt;
  }

  function createBreathState(params) {
    const secs = Math.max(1, Math.min(60, Math.floor(Number(params.secs) || 5)));
    return {
      entityId: String(params.entity || "").trim(),
      name: String(params.name || params.entity || "Site").trim(),
      url: String(params.url || "").trim(),
      lang: String(params.lang || "pt-BR").trim(),
      totalSeconds: secs,
      remainingSeconds: secs,
      done: false,
    };
  }

  function tickBreathState(state) {
    if (!state || state.remainingSeconds <= 0) return 0;
    state.remainingSeconds = Math.max(0, state.remainingSeconds - 1);
    return state.remainingSeconds;
  }

  function initBreathPage() {
    if (typeof document === "undefined" || typeof window === "undefined") return;
    const qs = new URLSearchParams(window.location.search);
    const state = createBreathState({
      entity: qs.get("entity"),
      name: qs.get("name"),
      secs: qs.get("secs"),
      url: qs.get("url"),
      lang: qs.get("lang"),
    });
    const t = resolveStrings(state.lang);

    const badgeEl = document.getElementById("breath-badge");
    const countdownEl = document.getElementById("breath-countdown");
    const questionEl = document.getElementById("breath-question");
    const subtitleEl = document.getElementById("breath-subtitle");
    const giveUpBtn = document.getElementById("btn-give-up");
    const openBtn = document.getElementById("btn-open");
    const errorEl = document.getElementById("breath-error");

    if (badgeEl) badgeEl.textContent = t.badge;
    if (questionEl) questionEl.textContent = t.question(state.name);
    if (subtitleEl) subtitleEl.textContent = t.subtitle;
    if (giveUpBtn) giveUpBtn.textContent = t.giveUp;

    function renderCountdown() {
      const rem = state.remainingSeconds;
      if (countdownEl) countdownEl.textContent = `${rem}s`;
      if (openBtn) {
        openBtn.disabled = rem > 0 || state.done;
        openBtn.textContent = rem > 0 ? `${t.open} (${rem})` : t.open;
      }
    }

    function sendBreathStart() {
      try {
        if (state.entityId && typeof chrome !== "undefined" && chrome.runtime && chrome.runtime.sendMessage) {
          chrome.runtime.sendMessage(
            {
              type: "CHRONOS_BREATH_START",
              entityId: state.entityId,
              entity: state.url || state.name,
            },
            () => {
              void (chrome.runtime && chrome.runtime.lastError);
            }
          );
        }
      } catch (_) {}
    }

    // Not history.back(): the previous entry is often the site itself, which asks for a new breath.
    function leavePage() {
      window.location.replace("about:blank");
    }

    renderCountdown();
    sendBreathStart();
    const timer = setInterval(() => {
      if (tickBreathState(state) <= 0) {
        clearInterval(timer);
      }
      renderCountdown();
    }, 1000);

    if (giveUpBtn) {
      giveUpBtn.addEventListener("click", () => {
        if (state.done) return;
        state.done = true;
        clearInterval(timer);
        giveUpBtn.disabled = true;
        if (openBtn) openBtn.disabled = true;
        try {
          chrome.runtime.sendMessage(
            {
              type: "CHRONOS_BREATH_GIVE_UP",
              entityId: state.entityId,
              entity: state.url || state.name,
            },
            leavePage
          );
        } catch (_) {
          leavePage();
        }
      });
    }

    if (openBtn) {
      openBtn.addEventListener("click", () => {
        if (state.done || state.remainingSeconds > 0) return;
        state.done = true;
        clearInterval(timer);
        openBtn.disabled = true;
        if (giveUpBtn) giveUpBtn.disabled = true;
        if (errorEl) {
          errorEl.hidden = true;
          errorEl.textContent = "";
        }
        const failOpen = (message) => {
          state.done = false;
          openBtn.disabled = false;
          if (giveUpBtn) giveUpBtn.disabled = false;
          if (errorEl) {
            errorEl.textContent = message || t.completeFailed;
            errorEl.hidden = false;
          }
          // The start may never have been recorded (app closed or restarting): without a new
          // one every click would fail. The server keeps a start that is still valid.
          sendBreathStart();
        };
        try {
          chrome.runtime.sendMessage(
            {
              type: "CHRONOS_BREATH_COMPLETE",
              entityId: state.entityId,
              entity: state.url || state.name,
              url: state.url,
            },
            (resp) => {
              const err = typeof chrome !== "undefined" && chrome.runtime && chrome.runtime.lastError;
              if (err || !resp || resp.success !== true) {
                failOpen((resp && resp.message) || "");
                return;
              }
              if (state.url && /^https?:/i.test(state.url)) {
                window.location.replace(state.url);
              }
            }
          );
        } catch (_) {
          failOpen("");
        }
      });
    }
  }

  if (typeof document !== "undefined") {
    if (document.readyState === "loading") {
      document.addEventListener("DOMContentLoaded", initBreathPage);
    } else {
      initBreathPage();
    }
  }

  globalScope.ChronosBreath = {
    createBreathState,
    tickBreathState,
    resolveStrings,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = globalScope.ChronosBreath;
  }
})(typeof globalThis !== "undefined" ? globalThis : this);
