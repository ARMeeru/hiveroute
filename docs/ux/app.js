/* ============================================================================
   HiveRoute v0.1.0 UX mockups · app.js
   Small, dependency-free interaction layer. Everything is local; no network.
   - hash routing between mock screens
   - theme (dark / light / system) and EN/RU dictionary
   - simulated swarm (pause / stop / switch / retry / pin, live progress)
   - board views, right-panel tabs, approvals, router traces, onboarding
   - plan modal, diagnostics copy, statistics export
   ========================================================================== */
(() => {
  "use strict";

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const on = (el, ev, fn) => el && el.addEventListener(ev, fn);

  const prefersReduced = () =>
    window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  /* ------------------------------------------------------------------ state */
  const WS_VARIANTS = new Set(["workspace", "ws-empty-projects", "ws-empty-tasks", "ws-codex", "ws-limit"]);
  const SCREENS = new Set([
    "workspace", "onboarding", "plan",
    "ws-empty-projects", "ws-empty-tasks", "ws-codex", "ws-limit",
    "approvals", "settings", "stats", "router", "diagnostics",
  ]);
  const state = {
    screen: "workspace",
    theme: "dark",
    lang: "en",
    viewport: "wide",
    boardView: "list",
    onboardStep: 1,
    codexSignedIn: false,
    settingsSection: "set-providers",
  };

  /* ---------------------------------------------------------------- i18n (RU) */
  const RU = {
    screens: "Экраны",
    mockHint: "Демо-данные · статика · открывается через file://",
    groupCore: "Основное",
    workspace: "Рабочая область",
    workspaceDesc: "Доска роя, композер, панели",
    onboarding: "Онбординг",
    onboardingDesc: "Мастер первого запуска из 5 шагов",
    planPreview: "План и стоимость",
    planPreviewDesc: "Модальное окно с оценкой DAG",
    groupStates: "Состояния workspace",
    emptyProjects: "Пусто · нет проектов",
    emptyProjectsDesc: "Первый запуск без проектов",
    emptyTasks: "Пусто · нет задач",
    emptyTasksDesc: "Тред с пустой доской",
    codexLoggedOut: "Ошибка · Codex не авторизован",
    codexLoggedOutDesc: "Восстановление через вход",
    limitFallback: "Лимит исчерпан → fallback",
    limitFallbackDesc: "Автоматическое переключение провайдера",
    groupOps: "Обзор и операции",
    approvals: "Согласования",
    approvalsDesc: "Очередь рисков с диффами",
    routerDecisions: "Решения роутера",
    routerDesc: "Объяснимость и результаты",
    statistics: "Статистика",
    statsDesc: "Успех, стоимость и экономия",
    settings: "Настройки",
    settingsDesc: "Все разделы конфигурации",
    diagnostics: "Диагностика",
    diagnosticsDesc: "Doctor, здоровье, отчёт",
    fullyStatic: "Полностью статично · без сетевых запросов",
    projects: "Проекты",
    searchThreads: "Поиск по тредам…",
    all: "Все",
    running: "Работают",
    waiting: "Ожидают",
    errors: "Ошибки",
    swarmBoard: "Доска роя",
    live: "Онлайн",
    list: "Список",
    dag: "DAG",
    timeline: "Таймлайн",
    panel: "Панель",
    limit5h: "5ч",
    limitWeekly: "Нед.",
    approvalsTitle: "Согласования",
    settingsTitle: "Настройки",
    statisticsTitle: "Статистика",
    routerTitle: "Решения роутера",
    diagnosticsTitle: "Диагностика",
  };

  const originals = new Map();
  const originalPlaceholders = new Map();
  $$("[data-i18n]").forEach((el) => originals.set(el, el.textContent));
  $$("[data-i18n-placeholder]").forEach((el) => originalPlaceholders.set(el, el.getAttribute("placeholder")));

  function applyLang(lang) {
    state.lang = lang === "ru" ? "ru" : "en";
    document.documentElement.lang = state.lang;
    $$("[data-i18n]").forEach((el) => {
      const key = el.dataset.i18n;
      const text = state.lang === "ru" && RU[key] != null ? RU[key] : originals.get(el);
      if (text != null) el.textContent = text;
    });
    $$("[data-i18n-placeholder]").forEach((el) => {
      const key = el.dataset.i18nPlaceholder;
      const text = state.lang === "ru" && RU[key] != null ? RU[key] : originalPlaceholders.get(el);
      if (text != null) el.setAttribute("placeholder", text);
    });
    $$("#langSeg [data-lang-opt]").forEach((b) => b.classList.toggle("is-active", b.dataset.langOpt === state.lang));
    const sel = $("#settingsLang");
    if (sel) sel.value = state.lang;
  }

  /* ------------------------------------------------------------------- theme */
  function setTheme(opt) {
    state.theme = ["dark", "light", "system"].includes(opt) ? opt : "dark";
    document.documentElement.dataset.theme = state.theme;
    $$("#themeSeg [data-theme-opt], #themeCards [data-theme-opt]").forEach((b) =>
      b.classList.toggle("is-active", b.dataset.themeOpt === state.theme)
    );
  }

  /* ------------------------------------------------------------------ toasts */
  let toastTimer = null;
  function toast(message, kind = "info") {
    const wrap = $("#toasts");
    if (!wrap) return;
    const el = document.createElement("div");
    el.className = "toast" + (kind === "ok" ? " toast-ok" : kind === "err" ? " toast-err" : "");
    const icon = kind === "err" ? "i-alert-circle" : kind === "ok" ? "i-check-circle" : "i-info";
    el.innerHTML = `<svg class="ic"><use href="#${icon}"/></svg><span></span>`;
    el.querySelector("span").textContent = message;
    wrap.appendChild(el);
    while (wrap.children.length > 3) wrap.firstElementChild.remove();
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      el.classList.add("is-leaving");
      setTimeout(() => el.remove(), 180);
    }, 3000);
  }

  /* --------------------------------------------------------------- utilities */
  const fmtTime = (sec) => {
    const m = Math.floor(sec / 60);
    const s = Math.floor(sec % 60);
    return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  };
  const fmtTokens = (n) => (n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));

  function setIcon(btn, id) {
    const use = btn && btn.querySelector("use");
    if (use) use.setAttribute("href", `#${id}`);
  }

  async function copyText(text, okMessage) {
    try {
      await navigator.clipboard.writeText(text);
      toast(okMessage, "ok");
    } catch (_) {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      let ok = false;
      try { ok = document.execCommand("copy"); } catch (_e) { ok = false; }
      ta.remove();
      toast(ok ? okMessage : "Copy failed · select the text manually", ok ? "ok" : "err");
    }
  }

  function download(name, content, type = "text/plain") {
    const blob = new Blob([content], { type });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = name;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1500);
  }

  /* --------------------------------------------------------------- routing */
  const sectionFor = (id) => (WS_VARIANTS.has(id) || id === "plan" ? "workspace" : id);
  const navFor = (id) => {
    if (WS_VARIANTS.has(id) || id === "plan") return "workspace";
    if (["approvals", "router", "stats", "settings", "diagnostics"].includes(id)) return id;
    return null;
  };

  function go(id) {
    if (!SCREENS.has(id)) id = "workspace";
    if (location.hash.slice(1) === id) render(id);
    else location.hash = id;
  }

  function render(id) {
    if (!SCREENS.has(id)) id = "workspace";
    state.screen = id;
    document.body.dataset.screen = id;

    const target = sectionFor(id);
    $$(".screen").forEach((s) => s.classList.toggle("is-active", s.dataset.screen === target));

    if (WS_VARIANTS.has(id)) applyWorkspaceVariant(id);
    else if (id !== "plan") applyWorkspaceVariant("workspace");

    if (id === "plan") openPlan(); else closePlan();

    const nav = navFor(id);
    $$("[data-nav]").forEach((a) => a.classList.toggle("is-active", a.dataset.nav === nav));
    $$("#screensMenu .screens-item").forEach((b) => b.classList.toggle("is-current", b.dataset.screen === id));

    closeScreensMenu();
    closeDrawers();
  }

  function syncFromHash() {
    const id = (location.hash || "#workspace").slice(1);
    render(SCREENS.has(id) ? id : "workspace");
  }

  on(window, "hashchange", syncFromHash);

  // any element with data-goto acts as a soft link between mock screens
  document.addEventListener("click", (e) => {
    const g = e.target.closest("[data-goto]");
    if (!g) return;
    e.preventDefault();
    go(g.dataset.goto);
  });

  /* -------------------------------------------------- workspace variants */
  function setTopbar(variant) {
    const fill = $("#topbarWeeklyFill");
    const meta = $("#topbarWeeklyMeta");
    const fiveFill = $("#topbar5hFill");
    const fiveMeta = $("#topbar5hMeta");
    const provider = $("#providerPillLabel");
    const sub = $("#providerSub");
    const dot = $("#providerDot");
    if (!fill) return;
    const limited = variant === "ws-limit";
    const signedOut = variant === "ws-codex";
    fill.style.width = signedOut ? "0%" : limited ? "100%" : "61%";
    fill.parentElement.classList.toggle("is-full", limited);
    meta.textContent = signedOut ? "sign in" : limited ? "100% · Mon 09:00" : "61% · Mon 09:00";
    fiveFill.style.width = signedOut ? "0%" : "38%";
    fiveMeta.textContent = signedOut ? "sign in" : "38% · 2h 10m";
    provider.textContent = limited ? "OpenCode" : "Codex";
    if (sub) sub.textContent = signedOut ? "signed out" : "active";
    dot.className = "dot " + (signedOut ? "dot-err" : limited ? "dot-wait" : "dot-ok");
    $$("#fallbackChain .fc-item").forEach((el, i) => el.classList.toggle("is-active", limited ? i === 1 : i === 0));
  }

  function applyWorkspaceVariant(id) {
    const emptyProjects = id === "ws-empty-projects";
    const emptyTasks = id === "ws-empty-tasks";
    const board = $("#board");
    const composer = $("#composer");
    if (board) board.hidden = emptyProjects || emptyTasks;
    if (composer) composer.hidden = emptyProjects;
    if ($("#wsEmptyProjects")) $("#wsEmptyProjects").hidden = !emptyProjects;
    if ($("#wsEmptyTasks")) $("#wsEmptyTasks").hidden = !emptyTasks;
    if ($("#wsBannerCodex")) $("#wsBannerCodex").hidden = id !== "ws-codex";
    if ($("#wsBannerLimit")) $("#wsBannerLimit").hidden = id !== "ws-limit";
    setTopbar(id);

    // In the empty-thread state, swap the active thread and clear the composer.
    const draft = $(".thread-draft");
    const input = $("#composerInput");
    const chips = $("#composerChips");
    if (emptyTasks) {
      if (input && input.dataset.saved === undefined) {
        input.dataset.saved = input.textContent;
        if (chips) chips.dataset.saved = chips.innerHTML;
        input.textContent = "";
        if (chips) chips.innerHTML = "";
      }
    } else if (input && input.dataset.saved !== undefined) {
      input.textContent = input.dataset.saved;
      delete input.dataset.saved;
      if (chips && chips.dataset.saved !== undefined) {
        chips.innerHTML = chips.dataset.saved;
        delete chips.dataset.saved;
      }
    }
    if (draft) {
      if (emptyTasks) {
        if (draft.hidden) {
          $$(".thread").forEach((t) => {
            if (t !== draft) {
              t.dataset.wasActive = t.classList.contains("is-active") ? "1" : "0";
              t.classList.remove("is-active");
            }
          });
        }
        draft.hidden = false;
        draft.classList.add("is-active");
      } else if (!draft.hidden) {
        draft.hidden = true;
        draft.classList.remove("is-active");
        $$('.thread[data-was-active="1"]').forEach((t) => t.classList.add("is-active"));
        $$(".thread").forEach((t) => delete t.dataset.wasActive);
      }
    }
  }

  /* ----------------------------------------------------- reviewer controls */
  const screensBtn = $("#screensBtn");
  const screensMenu = $("#screensMenu");
  function openScreensMenu() {
    screensMenu.hidden = false;
    screensBtn.setAttribute("aria-expanded", "true");
  }
  function closeScreensMenu() {
    if (!screensMenu || screensMenu.hidden) return;
    screensMenu.hidden = true;
    screensBtn.setAttribute("aria-expanded", "false");
  }
  on(screensBtn, "click", (e) => {
    e.stopPropagation();
    if (screensMenu.hidden) openScreensMenu(); else closeScreensMenu();
  });
  on(document, "click", (e) => {
    if (!screensMenu.hidden && !e.target.closest(".screens-wrap")) closeScreensMenu();
  });
  $$("#screensMenu .screens-item").forEach((b) => on(b, "click", () => go(b.dataset.screen)));

  $$("#viewportSeg [data-viewport]").forEach((b) =>
    on(b, "click", () => {
      setViewport(b.dataset.viewport);
      closeDrawers();
      $("#stage").scrollTop = 0;
      toast(state.viewport === "narrow" ? "Narrow preview · 390 × 844" : "Desktop preview · 1440 × 900");
    })
  );

  function setViewport(v) {
    state.viewport = v === "narrow" ? "narrow" : "wide";
    document.body.classList.toggle("view-narrow", state.viewport === "narrow");
    $$("#viewportSeg [data-viewport]").forEach((x) => x.classList.toggle("is-active", x.dataset.viewport === state.viewport));
  }

  $$("#themeSeg [data-theme-opt], #themeCards [data-theme-opt]").forEach((b) =>
    on(b, "click", () => setTheme(b.dataset.themeOpt))
  );
  $$("#langSeg [data-lang-opt]").forEach((b) => on(b, "click", () => applyLang(b.dataset.langOpt)));
  on($("#settingsLang"), "change", (e) => applyLang(e.target.value));

  /* --------------------------------------------------------------- drawers */
  const app = $("#app");
  const scrim = $("#scrim");
  const isNarrow = () => document.body.classList.contains("view-narrow") || window.innerWidth < 820;

  function setScrim(show) { if (scrim) scrim.hidden = !show; }
  function closeDrawers() {
    $("#sidebar")?.classList.remove("is-open");
    $("#rightpanel")?.classList.remove("is-open");
    setScrim(false);
  }
  on($("#sidebarToggle"), "click", () => {
    if (isNarrow()) {
      const side = $("#sidebar");
      const open = side.classList.toggle("is-open");
      $("#rightpanel")?.classList.remove("is-open");
      setScrim(open);
    } else {
      app.classList.toggle("sidebar-collapsed");
    }
  });
  on($("#sidebarCollapse"), "click", () => {
    if (isNarrow()) {
      $("#sidebar").classList.remove("is-open");
      setScrim(false);
    } else {
      app.classList.toggle("sidebar-collapsed");
    }
  });
  on($("#panelToggle"), "click", () => {
    const rp = $("#rightpanel");
    const open = rp.classList.toggle("is-open");
    $("#sidebar")?.classList.remove("is-open");
    setScrim(open);
  });
  on($("#rpClose"), "click", closeDrawers);
  on(scrim, "click", closeDrawers);

  /* ----------------------------------------------------- sidebar threads */
  const projectList = $("#projectList");
  on(projectList, "click", (e) => {
    const head = e.target.closest(".project-head");
    if (head) {
      const threads = head.nextElementSibling;
      const open = threads.hidden;
      threads.hidden = !open;
      head.classList.toggle("is-open", open);
      head.setAttribute("aria-expanded", String(open));
      setIcon(head.querySelector(".project-chev"), open ? "i-chevron-down" : "i-chevron-right");
      return;
    }
    const thread = e.target.closest(".thread");
    if (thread) {
      e.preventDefault();
      $$(".thread").forEach((t) => t.classList.remove("is-active"));
      thread.classList.add("is-active");
      if (thread.dataset.status === "waiting") go("approvals");
      else go("workspace");
    }
  });

  const threadSearch = $("#threadSearch");
  let threadFilter = "all";
  function filterThreads() {
    const q = threadSearch.value.trim().toLowerCase();
    $$(".thread", projectList).forEach((t) => {
      const text = (t.dataset.text || "") + " " + t.textContent.toLowerCase();
      const matchQ = !q || text.includes(q);
      const matchF = threadFilter === "all" || t.dataset.status === threadFilter;
      t.classList.toggle("is-filtered", !(matchQ && matchF));
    });
    $$(".project", projectList).forEach((p) => {
      const visible = $$(".thread:not(.is-filtered)", p).length;
      p.style.display = visible ? "" : "none";
    });
  }
  on(threadSearch, "input", filterThreads);
  $$("#threadFilters .chip").forEach((chip) =>
    on(chip, "click", () => {
      threadFilter = chip.dataset.filter;
      $$("#threadFilters .chip").forEach((c) => c.classList.toggle("is-active", c === chip));
      filterThreads();
    })
  );

  function addDemoProject() {
    const wrap = document.createElement("div");
    wrap.className = "project";
    wrap.innerHTML = `
      <button class="project-head is-open" aria-expanded="true">
        <svg class="ic project-chev"><use href="#i-chevron-down"/></svg>
        <span class="project-name">new-project</span><span class="project-count">1</span>
      </button>
      <div class="threads">
        <a class="thread" href="#workspace" data-status="running" data-text="new task">
          <span class="status-dot dot-run"></span>
          <span class="thread-body"><span class="thread-title">New task</span><span class="thread-meta">just now · 0 agents</span></span>
        </a>
      </div>`;
    projectList.prepend(wrap);
    projectList.scrollTop = 0;
  }
  on($("#newProjectBtn"), "click", () => {
    addDemoProject();
    toast("Demo project added · new-project", "ok");
    if (state.screen !== "workspace") go("workspace");
  });
  on($("#addProjectBtn"), "click", () => {
    addDemoProject();
    go("workspace");
    toast("Demo project added · hiveroute", "ok");
  });

  /* ------------------------------------------------------- board views */
  function setBoardView(view) {
    state.boardView = view;
    $$("#boardViewSeg [data-view]").forEach((b) => b.classList.toggle("is-active", b.dataset.view === view));
    $$(".board-view").forEach((v) => v.classList.toggle("is-active", v.dataset.view === view));
  }
  $$("#boardViewSeg [data-view]").forEach((b) => on(b, "click", () => setBoardView(b.dataset.view)));

  /* --------------------------------------------------- swarm simulation */
  const MODELS = ["codex-large", "codex-small", "local-fast", "fallback-1"];
  const EFFORTS = ["high", "medium", "low"];

  function updateBoardSummary() {
    const cards = $$(".agent-card");
    const count = (s) => cards.filter((c) => c.dataset.state === s).length;
    const summary = $("#boardSummary");
    if (summary) {
      summary.textContent = `${count("running")} running · ${count("waiting")} waiting · ${count("error")} error`;
    }
    const sb = $("#sbAgents");
    if (sb) sb.textContent = `${cards.length} agents · ${count("running")} running`;
  }

  function setAgentState(card, next) {
    card.dataset.state = next;
    const label = card.querySelector(".status-text");
    const dot = card.querySelector(".status-label .dot");
    if (label) label.textContent = next.charAt(0).toUpperCase() + next.slice(1);
    if (dot) dot.className = "dot " + (next === "running" ? "dot-run" : next === "waiting" ? "dot-wait" : next === "error" ? "dot-err" : "dot-done");
    card.classList.toggle("agent-error", next === "error");
    card.classList.toggle("agent-waiting", next === "waiting");
    card.classList.toggle("agent-done", next === "done");
  }

  function setAgentProgress(card, pct) {
    card.dataset.progress = String(pct);
    const bar = card.querySelector(".agent-progress .meter > span");
    const label = card.querySelector(".agent-pct");
    if (bar) bar.style.width = pct + "%";
    if (label) label.textContent = pct + "%";
  }

  $("#board")?.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-act]");
    if (!btn) return;
    const card = btn.closest(".agent-card");
    if (!card) return;
    const act = btn.dataset.act;
    const name = card.querySelector(".agent-name").textContent;

    if (act === "pin") {
      const pinned = btn.getAttribute("aria-pressed") !== "true";
      btn.setAttribute("aria-pressed", String(pinned));
      card.classList.toggle("is-pinned", pinned);
      toast(pinned ? `Pinned ${name}` : `Unpinned ${name}`);
      return;
    }

    if (act === "pause") {
      if (card.dataset.state === "running") {
        setAgentState(card, "paused");
        btn.querySelector("span").textContent = "Resume";
        setIcon(btn, "i-play");
        toast(`Paused ${name}`);
      } else if (card.dataset.state === "paused") {
        setAgentState(card, "running");
        btn.querySelector("span").textContent = "Pause";
        setIcon(btn, "i-pause");
        toast(`Resumed ${name}`);
      } else {
        toast(`${name} is not running · use Retry other to restart`, "err");
      }
      updateBoardSummary();
      return;
    }

    if (act === "stop") {
      setAgentState(card, "done");
      setAgentProgress(card, 100);
      toast(`Stopped ${name} · partial work kept in the worktree`, "err");
      updateBoardSummary();
      return;
    }

    if (act === "switch") {
      const modelEl = card.querySelector(".model-name");
      const effortEl = card.querySelector(".effort");
      const current = MODELS.indexOf(modelEl.textContent);
      const next = MODELS[(current + 1) % MODELS.length];
      const effort = EFFORTS[(EFFORTS.indexOf(effortEl.textContent.replace("effort ", "")) + 1) % EFFORTS.length];
      modelEl.textContent = next;
      effortEl.textContent = "effort " + effort;
      card.dataset.model = next;
      card.dataset.effort = effort;
      toast(`Switched ${name} → ${next} · ${effort}`);
      return;
    }

    if (act === "retry") {
      const modelEl = card.querySelector(".model-name");
      const current = MODELS.indexOf(modelEl.textContent);
      const next = MODELS[(current + 1) % MODELS.length];
      modelEl.textContent = next;
      card.dataset.model = next;
      setAgentState(card, "running");
      setAgentProgress(card, 8);
      toast(`Retrying ${name} on ${next} · medium`, "ok");
      updateBoardSummary();
      return;
    }

    if (act === "review") { go("approvals"); return; }

    if (act === "viewdiff") {
      switchRightPanel("diff");
      if (isNarrow()) {
        $("#rightpanel").classList.add("is-open");
        setScrim(true);
      }
      toast("Opened the diff for the completed task");
    }
  });

  // live progress
  setInterval(() => {
    $$('.agent-card[data-state="running"]').forEach((card) => {
      let pct = Number(card.dataset.progress || 0);
      if (pct >= 96) return;
      pct = Math.min(96, pct + 1 + Math.floor(Math.random() * 3));
      setAgentProgress(card, pct);
      let tokens = Number(card.dataset.tokens || 0);
      tokens += 150 + Math.floor(Math.random() * 320);
      card.dataset.tokens = String(tokens);
      const tokEl = card.querySelector(".agent-tokens");
      if (tokEl) tokEl.textContent = fmtTokens(tokens);
      const elapsed = Number(card.dataset.elapsed || 0) + 2;
      card.dataset.elapsed = String(elapsed);
      const elEl = card.querySelector(".agent-elapsed");
      if (elEl) elEl.textContent = fmtTime(elapsed);
    });
  }, 1600);

  // DAG nodes
  $$(".dag-node").forEach((node) =>
    on(node, "click", () => {
      const id = node.dataset.agent;
      if (!id) { toast("Merge queue · deferred behind 2 claims"); return; }
      const card = $(`.agent-card[data-agent="${id}"]`);
      if (!card) return;
      setBoardView("list");
      card.scrollIntoView({ block: "center", behavior: prefersReduced() ? "auto" : "smooth" });
      card.classList.add("flash");
      setTimeout(() => card.classList.remove("flash"), 900);
      toast(`${card.querySelector(".agent-name").textContent} · ${card.dataset.progress}% · ${card.querySelector(".agent-action").textContent.trim()}`);
    })
  );
  $$(".dag-node[tabindex]").forEach((node) =>
    on(node, "keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); node.click(); }
    })
  );

  /* ------------------------------------------------------ right panel */
  function switchRightPanel(tab) {
    $$(".rp-tab").forEach((b) => {
      const active = b.dataset.rp === tab;
      b.classList.toggle("is-active", active);
      b.setAttribute("aria-selected", String(active));
    });
    $$(".rp-pane").forEach((p) => p.classList.toggle("is-active", p.dataset.rpPane === tab));
  }
  $$(".rp-tab").forEach((b) => on(b, "click", () => switchRightPanel(b.dataset.rp)));

  on($("[data-copy-terminal]"), "click", () => {
    const text = ($("#terminalLog")?.textContent || "").replace(/▋/g, "").trim();
    copyText(text, "Terminal output copied");
  });

  const ARTIFACTS = {
    patch: { name: "patch.diff", type: "text/x-diff", body: "diff --git a/crates/core/src/merge.rs b/crates/core/src/merge.rs\n--- a/crates/core/src/merge.rs\n+++ b/crates/core/src/merge.rs\n@@ -142,7 +142,9 @@ fn retry_claim(&mut self, id: ClaimId)\n-    if attempt > MAX_RETRIES { return Err(Exhausted); }\n+    if attempt >= self.policy.max_retries() {\n+        return self.defer_or_fallback(id, attempt);\n+    }\n" },
    test: { name: "test-report.md", type: "text/markdown", body: "# Test report\n\n- cargo test -p hive-core: 41 passed, 0 failed, 1 ignored\n- cargo clippy --workspace -- -D warnings: clean\n- cargo fmt --all -- --check: clean\n" },
    trace: { name: "router-trace.json", type: "application/json", body: JSON.stringify({ policy: "v7", seed: 42, chosen: "codex-large", tier: "L", score: 0.78, threshold: 0.55, alternatives: ["codex-small:0.71", "local-fast:0.52"], estimated_cost_pct: [2.6, 4.1] }, null, 2) },
    audit: { name: "security-audit.log", type: "text/plain", body: "2026-12-18T09:44:02Z containment=ok secrets=0 network_hosts=3 approvals=3\naudit_chain=valid entries=1284 head=sha256:6f2c…\n" },
  };
  $$(".artifact-dl").forEach((b) =>
    on(b, "click", () => {
      const a = ARTIFACTS[b.dataset.artifact];
      if (!a) return;
      download(a.name, a.body, a.type);
      toast(`Prepared ${a.name}`, "ok");
    })
  );

  /* --------------------------------------------------------- composer */
  const composerInput = $("#composerInput");
  const modelMenu = $("#modelMenu");
  const modelBtn = $("#modelBtn");
  function closeModelMenu() {
    if (!modelMenu || modelMenu.hidden) return;
    modelMenu.hidden = true;
    modelBtn.setAttribute("aria-expanded", "false");
  }
  on(modelBtn, "click", (e) => {
    e.stopPropagation();
    modelMenu.hidden = !modelMenu.hidden;
    modelBtn.setAttribute("aria-expanded", String(!modelMenu.hidden));
  });
  on(document, "click", (e) => {
    if (!modelMenu.hidden && !e.target.closest("#modelSelectWrap")) closeModelMenu();
  });
  $$("#modelMenu .pop-item").forEach((item) =>
    on(item, "click", () => {
      $("#modelLabel").textContent = item.dataset.model;
      $$("#modelMenu .pop-item").forEach((x) => x.classList.toggle("is-selected", x === item));
      closeModelMenu();
      updateRouterLine();
    })
  );

  function activeSeg(sel) {
    return $(`${sel} button.is-active`)?.dataset.effort || $(`${sel} button.is-active`)?.dataset.mode || "";
  }
  function updateRouterLine() {
    const effort = activeSeg("#effortSeg");
    const mode = activeSeg("#modeSeg");
    const model = $("#modelLabel").textContent;
    const tier = effort === "high" ? "large" : effort === "low" ? "small" : "medium";
    const est = mode === "quality" ? "5–9%" : mode === "cost" ? "1–3%" : "3–5%";
    const line = $("#routerLine");
    line.innerHTML = `<span class="router-tier">${tier}</span> · 2 files, tests present · weekly 61% · est ~${est}${model !== "Auto" ? ` · pinned ${model}` : ""}`;
  }
  $$("#effortSeg button").forEach((b) =>
    on(b, "click", () => {
      $$("#effortSeg button").forEach((x) => x.classList.toggle("is-active", x === b));
      updateRouterLine();
    })
  );
  $$("#modeSeg button").forEach((b) =>
    on(b, "click", () => {
      $$("#modeSeg button").forEach((x) => x.classList.toggle("is-active", x === b));
      updateRouterLine();
    })
  );

  const ATTACHMENTS = ["crates/router/src/lib.rs", "docs/ROUTER_POLICY.md", "Cargo.toml", "merge_test.rs"];
  let attachIndex = 0;
  on($("#attachBtn"), "click", () => {
    const name = ATTACHMENTS[attachIndex++ % ATTACHMENTS.length];
    const chip = document.createElement("span");
    chip.className = "attach-chip";
    chip.innerHTML = `<svg class="ic"><use href="#i-file"/></svg> <span></span> <button type="button" class="chip-x" aria-label="Remove attachment"><svg class="ic"><use href="#i-x"/></svg></button>`;
    chip.querySelector("span").textContent = name;
    $("#composerChips").appendChild(chip);
    toast(`Attached ${name}`);
  });
  on($("#composerChips"), "click", (e) => {
    const x = e.target.closest(".chip-x");
    if (x) x.closest(".attach-chip").remove();
  });
  on($("#mentionBtn"), "click", () => {
    composerInput.focus();
    composerInput.textContent += (composerInput.textContent.endsWith(" ") ? "" : " ") + "@";
    toast("@ mention · type a file name");
  });

  on($("#previewBtn"), "click", () => go("plan"));

  on($("#composer"), "submit", (e) => {
    e.preventDefault();
    runSwarm();
  });
  on(composerInput, "keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); runSwarm(); }
  });

  function runSwarm() {
    if (state.screen === "ws-codex") {
      toast("Sign in to Codex before running the swarm", "err");
      return;
    }
    let started = 0;
    $$(".agent-card").forEach((card) => {
      if (card.dataset.state === "paused") {
        setAgentState(card, "running");
        started++;
      }
    });
    updateBoardSummary();
    toast(started ? `Resumed ${started} agents · routing to codex-large` : "Swarm running · router picked codex-large (L) · est 3–5%", "ok");
  }

  on($("#signInBtn"), "click", () => { go("onboarding"); setOnboardStep(2); });
  on($("#firstTaskBtn"), "click", () => { go("workspace"); composerInput.focus(); toast("Composer focused · describe the first task"); });

  /* --------------------------------------------------------- plan modal */
  const planModal = $("#planModal");
  function openPlan() {
    if (!planModal) return;
    planModal.hidden = false;
    setTimeout(() => $("#planConfirm")?.focus(), 20);
  }
  function closePlan() {
    if (planModal && !planModal.hidden) planModal.hidden = true;
  }
  function closePlanRoute() {
    closePlan();
    if (location.hash === "#plan") go("workspace");
  }
  $$("[data-close-plan]").forEach((b) => on(b, "click", closePlanRoute));
  on(planModal, "click", (e) => { if (e.target === planModal) closePlanRoute(); });
  on($("#planConfirm"), "click", () => {
    closePlanRoute();
    toast("Plan confirmed · 4 agents queued · est 8–14%", "ok");
  });

  /* --------------------------------------------------------- approvals */
  function updateApprovalCounts() {
    const visible = $$(".approval:not(.is-resolved):not(.is-hidden)");
    const open = $$(".approval:not(.is-resolved)");
    const pending = visible.length;
    const count = $("#approvalCount");
    if (count) count.textContent = `${open.length} pending`;
    const group = $("#approvalGroupCount");
    if (group) group.textContent = String(open.length);
    const empty = $("#approvalEmpty");
    if (empty) empty.hidden = pending !== 0;
    const navCount = $('.sidebar-nav [data-nav="approvals"] .nav-count');
    if (navCount) navCount.textContent = String(open.length);
    const rpBadge = $('.rp-tab[data-rp="approvals"] .rp-badge');
    if (rpBadge) rpBadge.textContent = String(open.length);
  }

  function resolveApproval(card, mode) {
    if (!card || card.classList.contains("is-resolved")) return;
    card.classList.add("is-resolved");
    card.classList.toggle("is-denied", mode === "deny");
    const line = card.querySelector(".approval-resolved");
    if (line) {
      line.hidden = false;
      const txt = line.querySelector(".resolved-text");
      if (txt) txt.textContent = mode === "deny" ? "Denied" : mode === "session" ? "Allowed for session" : "Allowed";
    }
    updateApprovalCounts();
    toast(mode === "deny" ? "Request denied · recorded in the audit chain" : mode === "session" ? "Allowed for this session" : "Request allowed", mode === "deny" ? "err" : "ok");
  }

  $("#approvalList")?.addEventListener("click", (e) => {
    const action = e.target.closest("[data-approval]");
    if (action) { resolveApproval(action.closest(".approval"), action.dataset.approval); return; }
    const undo = e.target.closest("[data-approval-undo]");
    if (undo) {
      const card = undo.closest(".approval");
      card.classList.remove("is-resolved", "is-denied");
      const line = card.querySelector(".approval-resolved");
      if (line) line.hidden = true;
      updateApprovalCounts();
      toast("Decision undone");
    }
  });

  $$("#riskFilter [data-risk]").forEach((b) =>
    on(b, "click", () => {
      const risk = b.dataset.risk;
      $$("#riskFilter [data-risk]").forEach((x) => x.classList.toggle("is-active", x === b));
      $$(".approval").forEach((card) => card.classList.toggle("is-hidden", risk !== "all" && card.dataset.risk !== risk));
      updateApprovalCounts();
    })
  );

  on($("#approvalRefresh"), "click", () => {
    $$(".approval").forEach((card) => {
      card.classList.remove("is-resolved", "is-denied");
      const line = card.querySelector(".approval-resolved");
      if (line) line.hidden = true;
    });
    updateApprovalCounts();
    toast("Approval queue refreshed", "ok");
  });

  $$(".mini-actions [data-deny-mini]").forEach((b) =>
    on(b, "click", () => {
      const mini = b.closest(".mini-approval");
      mini.style.opacity = "0.55";
      mini.querySelectorAll("button").forEach((x) => (x.disabled = true));
      toast("Request denied · audit entry written", "err");
    })
  );

  document.addEventListener("keydown", (e) => {
    const tag = (e.target.tagName || "").toLowerCase();
    const editing = ["input", "textarea", "select"].includes(tag) || e.target.isContentEditable;
    if (e.key === "Escape") {
      if (!planModal.hidden) { closePlanRoute(); return; }
      if (!screensMenu.hidden) { closeScreensMenu(); return; }
      closeModelMenu();
      closeDrawers();
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      openScreensMenu();
      return;
    }
    if (editing) return;
    if (e.key === "/") { e.preventDefault(); threadSearch.focus(); return; }
    if (state.screen === "approvals" && ["a", "d", "s"].includes(e.key.toLowerCase())) {
      const card = $(".approval:not(.is-resolved):not(.is-hidden)");
      if (card) {
        e.preventDefault();
        resolveApproval(card, e.key.toLowerCase() === "a" ? "allow" : e.key.toLowerCase() === "d" ? "deny" : "session");
      }
    }
  });

  /* ----------------------------------------------------------- settings */
  $$(".settings-nav [data-settings]").forEach((b) =>
    on(b, "click", () => {
      const id = b.dataset.settings;
      state.settingsSection = id;
      $$(".settings-nav [data-settings]").forEach((x) => x.classList.toggle("is-active", x === b));
      const target = document.getElementById(id);
      if (target) target.scrollIntoView({ behavior: prefersReduced() ? "auto" : "smooth", block: "start" });
    })
  );
  on($("#settingsSave"), "click", () => toast("Settings saved · router policy v8", "ok"));
  on($("#verifyAdd"), "click", () => {
    const row = document.createElement("div");
    row.className = "verify-row";
    row.innerHTML = `<label class="switch"><input type="checkbox" checked /><span></span></label>
      <span class="mono verify-cmd">cargo test -p hive-security</span>
      <span class="verify-meta">timeout 120s</span>
      <button type="button" class="icon-btn" aria-label="Remove"><svg class="ic"><use href="#i-trash"/></svg></button>`;
    row.querySelector(".icon-btn").addEventListener("click", () => row.remove());
    $("#set-verify").appendChild(row);
    toast("Verification command added");
  });
  on($("#fallbackReset"), "click", () => toast("Fallback order reset · Codex → OpenCode → Local", "ok"));
  on($("#mcpAdd"), "click", () => {
    const row = document.createElement("div");
    row.className = "settings-row";
    row.innerHTML = `<div class="settings-row-main"><strong>new-server</strong><small class="mono">not configured · add a command to connect</small></div><span class="badge badge-quiet">offline</span><label class="switch"><input type="checkbox" /><span></span></label>`;
    $("#set-mcp").appendChild(row);
    toast("MCP server slot added · configure its command");
  });
  on($("#vacuumBtn"), "click", () => toast("Database vacuumed · 184 MB → 171 MB", "ok"));
  on($("#exportBtn"), "click", () => { download("hiveroute-export.json", JSON.stringify({ version: "0.1.0", exported_at: new Date().toISOString(), projects: ["hiveroute", "acme-api"], note: "mock export" }, null, 2), "application/json"); toast("Export prepared", "ok"); });
  on($("#importBtn"), "click", () => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = ".json,.db";
    input.addEventListener("change", () => toast(input.files[0] ? `Selected ${input.files[0].name} · import validated locally` : "No file selected", input.files[0] ? "ok" : "info"));
    input.click();
  });

  /* ------------------------------------------------------- statistics */
  const RANGE_LABEL = { "7d": "Last 7 days", "30d": "Last 30 days", "90d": "Last 90 days" };
  $$("#statsRange [data-range]").forEach((b) =>
    on(b, "click", () => {
      $$("#statsRange [data-range]").forEach((x) => x.classList.toggle("is-active", x === b));
      $("#statsRangeLabel").textContent = RANGE_LABEL[b.dataset.range];
      toast(`Range · ${RANGE_LABEL[b.dataset.range]}`);
    })
  );
  on($("#statsExport"), "click", () => {
    const rows = [["model", "task_type", "tier", "runs", "success", "avg_cost_pct", "p50"]];
    $$(".stats-table tbody tr").forEach((tr) => {
      const c = $$("td", tr).map((td) => td.textContent.trim().replace(/\s+/g, " "));
      rows.push([c[0], c[1], c[2], c[3], c[4], c[5], c[6]]);
    });
    download("hiveroute-stats.csv", rows.map((r) => r.map((v) => `"${v.replace(/"/g, '""')}"`).join(",")).join("\n"), "text/csv");
    toast("Statistics exported as CSV", "ok");
  });
  on($("#savingsWhy"), "click", () =>
    toast("Savings compare the same task outcomes with a high-tier baseline. Only tasks with a baseline are counted.")
  );

  /* ---------------------------------------------------- router decisions */
  let erroneous = new Set();
  function updateDecisionCounts() {
    const rows = $$(".decision-row");
    const wrong = rows.filter((r) => r.dataset.erroneous === "true").length;
    const all = rows.length;
    if ($("#decisionErrCount")) $("#decisionErrCount").textContent = String(wrong);
    if ($("#decisionAllCount")) $("#decisionAllCount").textContent = String(all);
  }
  $$("#decisionTable [data-why]").forEach((b) =>
    on(b, "click", () => {
      const why = b.closest("tr").nextElementSibling;
      if (!why || !why.classList.contains("why-row")) return;
      const open = why.hidden;
      why.hidden = !open;
      b.setAttribute("aria-expanded", String(open));
    })
  );
  $$("#decisionTable [data-mark-wrong]").forEach((b) =>
    on(b, "click", () => {
      const row = b.closest("tr").previousElementSibling;
      const wrong = row.dataset.erroneous !== "true";
      row.dataset.erroneous = String(wrong);
      row.classList.toggle("is-wrong", wrong);
      if (wrong) erroneous.add(row); else erroneous.delete(row);
      if (b.lastChild && b.lastChild.nodeType === 3) b.lastChild.textContent = wrong ? " Feedback recorded" : " Mark as wrong";
      updateDecisionCounts();
      toast(wrong ? "Marked as wrong · feedback stored locally" : "Feedback removed", wrong ? "err" : "info");
    })
  );
  $$("#decisionFilter [data-decision]").forEach((b) =>
    on(b, "click", () => {
      const filter = b.dataset.decision;
      $$("#decisionFilter [data-decision]").forEach((x) => x.classList.toggle("is-active", x === b));
      let visible = 0;
      $$("#decisionTable .decision-row").forEach((row) => {
        const match =
          filter === "all" ||
          (filter === "erroneous" && row.dataset.erroneous === "true") ||
          row.dataset.outcome === filter;
        row.classList.toggle("is-hidden", !match);
        if (match) visible++;
        const why = row.nextElementSibling;
        if (why && why.classList.contains("why-row")) {
          why.hidden = true;
          row.querySelector("[data-why]")?.setAttribute("aria-expanded", "false");
        }
      });
      $("#decisionEmpty").hidden = visible !== 0;
    })
  );
  on($("#routerExport"), "click", () => {
    download("router-decisions.json", JSON.stringify({ policy: "v7", seed: 42, exported_at: new Date().toISOString(), decisions: $$(".decision-row").map((r) => ({ task: r.children[1].textContent, chosen: r.children[2].textContent, tier: r.children[3].textContent, outcome: r.dataset.outcome, erroneous: r.dataset.erroneous === "true" })) }, null, 2), "application/json");
    toast("Router trace exported", "ok");
  });

  /* --------------------------------------------------------- diagnostics */
  const DOCTOR_REPORT = [
    "HiveRoute doctor report (no secrets)",
    `generated: ${new Date().toISOString()}`,
    "hiveroute 0.1.0 · codex-cli 0.174.0 · rustc 1.99.1 (MSVC)",
    "database: AppData/Local/hiveroute/hive.db · 184 MB · 17 migrations",
    "checks:",
    "  pass  Rust toolchain",
    "  pass  Codex app-server (handshake 84 ms)",
    "  pass  SQLite database",
    "  pass  Git repository (main)",
    "  pass  Credential store (Windows Credential Manager)",
    "  warn  Provider health · OpenCode latency 840 ms",
    "  pass  Local classifier · local-fast 128 tok/s",
    "  pass  Network policy · 3 hosts allowed, deny by default",
    "metrics: error rate 1.8%, decision latency p50 3 ms, queue 0",
  ].join("\n");

  on($("#copyReportBtn"), "click", () => copyText(DOCTOR_REPORT, "Report copied · no secrets included"));
  on($("#copyPathsBtn"), "click", () => copyText("hiveroute: C:\\ProjectC\\HiveRoute\ncodex: C:\\Users\\aleksey.sazonov\\AppData\\Roaming\\npm\\codex.cmd\ndb: C:\\Users\\aleksey.sazonov\\AppData\\Local\\hiveroute\\hive.db", "Paths copied"));
  on($("#runDoctorBtn"), "click", () => {
    const btn = $("#runDoctorBtn");
    if (btn.disabled) return;
    btn.disabled = true;
    const old = btn.innerHTML;
    btn.innerHTML = '<svg class="ic"><use href="#i-activity"/></svg> Running…';
    setTimeout(() => {
      btn.disabled = false;
      btn.innerHTML = old;
      const stamp = $("#doctorTimestamp");
      const time = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
      stamp.textContent = `Last run today ${time} · 7 passed · 1 warning`;
      toast("Doctor finished · 7 passed, 1 warning", "ok");
    }, 900);
  });

  /* --------------------------------------------------------- onboarding */
  const obHint = [
    "Codex is detected automatically.",
    "HiveRoute never copies your credentials.",
    "You can enable or disable providers later.",
    "Benchmarks run locally and stay on disk.",
    "You can change every rule later.",
  ];

  function setOnboardStep(n) {
    state.onboardStep = Math.min(5, Math.max(1, n));
    const step = state.onboardStep;
    $$(".ob-panel").forEach((p) => p.classList.toggle("is-active", Number(p.dataset.step) === step));
    $$(".ob-step-item").forEach((item) => {
      const target = Number(item.dataset.stepTarget);
      item.classList.toggle("is-active", target === step);
      item.classList.toggle("is-done", target < step);
    });
    $("#obStepNow").textContent = String(step);
    $("#obMeter").style.width = step * 20 + "%";
    $("#obBack").disabled = step === 1;
    $("#obHint").textContent = obHint[step - 1];
    $("#obNext").innerHTML = step === 5
      ? 'Finish setup <svg class="ic"><use href="#i-check"/></svg>'
      : 'Next <svg class="ic"><use href="#i-chevron-right"/></svg>';
    $(".onboard-panels").scrollTop = 0;
  }
  on($("#obNext"), "click", () => {
    if (state.onboardStep < 5) setOnboardStep(state.onboardStep + 1);
    else { go("workspace"); toast("Setup complete · welcome to HiveRoute", "ok"); }
  });
  on($("#obBack"), "click", () => setOnboardStep(state.onboardStep - 1));
  on($("#onboardSkip"), "click", () => { go("workspace"); toast("Setup skipped · defaults applied"); });
  $$(".ob-step-item").forEach((item) => on(item, "click", () => setOnboardStep(Number(item.dataset.stepTarget))));

  on($("#scanBtn"), "click", () => {
    const btn = $("#scanBtn");
    if (btn.disabled) return;
    btn.disabled = true;
    const old = btn.innerHTML;
    btn.innerHTML = '<svg class="ic"><use href="#i-retry"/></svg> Scanning…';
    setTimeout(() => { btn.disabled = false; btn.innerHTML = old; toast("Codex detected · 0.174.0", "ok"); }, 900);
  });

  on($("#codexLoginBtn"), "click", () => {
    state.codexSignedIn = !state.codexSignedIn;
    const signed = state.codexSignedIn;
    $("#loginTitle").firstChild.textContent = signed ? "Signed in " : "Not signed in ";
    $("#loginBadge").textContent = signed ? "Ready" : "Action needed";
    $("#loginBadge").className = "badge " + (signed ? "badge-ok" : "badge-warn");
    $("#loginMeta").textContent = signed
      ? "Session managed by the Codex CLI. Subscription limits are available."
      : "Run the official Codex login. Subscription limits become available after this step.";
    $("#loginIcon").className = "detect-ic " + (signed ? "detect-ok" : "");
    $("#loginIcon").querySelector("use").setAttribute("href", signed ? "#i-check-circle" : "#i-key");
    $("#codexLoginBtn").innerHTML = signed
      ? '<svg class="ic"><use href="#i-check"/></svg> Signed in'
      : '<svg class="ic"><use href="#i-external"/></svg> Sign in with Codex';
    toast(signed ? "Signed in via the official Codex session" : "Signed out of the mock session", signed ? "ok" : "info");
  });

  on($("#benchBtn"), "click", () => {
    const btn = $("#benchBtn");
    if (btn.disabled) return;
    btn.disabled = true;
    const old = btn.innerHTML;
    btn.innerHTML = '<svg class="ic"><use href="#i-retry"/></svg> Benchmarking…';
    const bars = $$(".bench-bar");
    bars.forEach((b) => (b.style.width = "4%"));
    [38, 61, 74].forEach((w, i) => setTimeout(() => { if (bars[i]) bars[i].style.width = w + "%"; }, 250 * (i + 1)));
    setTimeout(() => {
      btn.disabled = false;
      btn.innerHTML = old;
      if (bars[0]) bars[0].style.width = "68%";
      if (bars[1]) bars[1].style.width = "44%";
      if (bars[2]) bars[2].style.width = "82%";
      $("#benchResult").innerHTML = '<span class="badge badge-ok">Recommended</span> <strong>local-fast</strong> for classification · 128 tok/s · 1.1 GB RAM';
      toast("Benchmark complete · local-fast recommended", "ok");
    }, 1200);
  });

  /* ------------------------------------------------------------- boot */
  const params = new URLSearchParams(location.search);
  const startId = (location.hash || "#workspace").slice(1);
  if (SCREENS.has(startId)) render(startId); else render("workspace");
  if (params.get("view")) setBoardView(params.get("view"));
  setOnboardStep(1);
  if (params.get("step")) setOnboardStep(Number(params.get("step")));
  updateBoardSummary();
  updateApprovalCounts();
  updateDecisionCounts();
  $$('.decision-row[data-erroneous="true"]').forEach((row) => {
    const b = row.nextElementSibling?.querySelector("[data-mark-wrong]");
    if (b && b.lastChild && b.lastChild.nodeType === 3) b.lastChild.textContent = " Feedback recorded";
  });
  applyLang(params.get("lang") === "ru" ? "ru" : "en");
  setTheme(params.get("theme") || "dark");
  setViewport(params.get("viewport") === "narrow" ? "narrow" : "wide");
})();
