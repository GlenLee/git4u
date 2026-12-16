import { computed, ref, shallowRef, watch } from "vue";
import { defineStore } from "pinia";
import { api, errorText, isTauri, notifyUiSettingsChanged, pickFolder } from "@/ipc";
import type {
  BranchInfo,
  CommitSummary,
  ConflictCheck,
  ConflictOverview,
  ConflictSides,
  PushAuditReport,
  RepoStatus,
  RepoSummary,
  ResolveRequest,
  SettingsView,
  TagInfo,
  UndoPlan,
} from "@/ipc/types";
import {
  DEFAULT_COMMIT_TYPES,
  migrateCommitTypes,
  type CommitType,
} from "@/lib/commitFormat";
import { setLanguage, t, type UiLanguage } from "@/lib/i18n";
import { applyTheme, naiveTheme, type ThemeMode } from "@/styles/tokens";

export type UiTheme = ThemeMode | "system";

export interface UiSettings {
  theme: UiTheme;
  language: UiLanguage;
  fileView: "list" | "tree";
  diffMode: "side" | "unified";
  refreshInterval: number;
  /** 从 URL 导入时的默认父目录；仍由用户在导入对话框确认最终路径。 */
  defaultWorkDir: string;
  /** 提交信息类型前缀，按顺序展示在提交面板。 */
  commitTypes: CommitType[];
  /** 按下的前缀按钮/AI 填写用图标替换文字前缀。 */
  commitPrefixIcons: boolean;
  /** 自定义 AI 提示词；留空用内置提示词。 */
  aiPrompt: string;
}

const UI_SETTINGS_KEY = "git4u.settings";
const UI_DEFAULTS: UiSettings = {
  theme: "system",
  language: "zh",
  fileView: "list",
  diffMode: "side",
  refreshInterval: 5000,
  defaultWorkDir: "",
  commitTypes: DEFAULT_COMMIT_TYPES,
  commitPrefixIcons: true,
  aiPrompt: "",
};

function defaultSettings(): UiSettings {
  return {
    ...UI_DEFAULTS,
    commitTypes: DEFAULT_COMMIT_TYPES.map((item) => ({ ...item })),
  };
}

export function loadUiSettings(): UiSettings {
  return parseUiSettings(localStorage.getItem(UI_SETTINGS_KEY));
}

function parseUiSettings(raw: string | null): UiSettings {
  const settings = defaultSettings();
  let hasSaved = false;

  if (raw) {
    try {
      const parsed = JSON.parse(raw) as Partial<UiSettings>;
      if (parsed.theme === "dark" || parsed.theme === "light" || parsed.theme === "system") {
        settings.theme = parsed.theme;
      }
      if (parsed.language === "zh" || parsed.language === "en") {
        settings.language = parsed.language;
      }
      if (parsed.fileView === "list" || parsed.fileView === "tree") {
        settings.fileView = parsed.fileView;
      }
      if (parsed.diffMode === "side" || parsed.diffMode === "unified") {
        settings.diffMode = parsed.diffMode;
      }
      if (typeof parsed.refreshInterval === "number") {
        settings.refreshInterval = parsed.refreshInterval;
      }
      if (typeof parsed.defaultWorkDir === "string") {
        settings.defaultWorkDir = parsed.defaultWorkDir;
      }
      if (typeof parsed.aiPrompt === "string") {
        settings.aiPrompt = parsed.aiPrompt;
      }
      if (typeof parsed.commitPrefixIcons === "boolean") {
        settings.commitPrefixIcons = parsed.commitPrefixIcons;
      }
      if (Array.isArray(parsed.commitTypes)) {
        settings.commitTypes = migrateCommitTypes(
          parsed.commitTypes
            .filter(
              (item): item is CommitType =>
                !!item &&
                typeof item.name === "string" &&
                typeof item.prefix === "string",
            )
            .map((item) => ({
              name: item.name,
              prefix: item.prefix,
              ...(typeof item.label === "string" ? { label: item.label } : {}),
            })),
        );
      }
      hasSaved = true;
    } catch {
      // 损坏的本地设置回退到默认值。
    }
  }

  // 从 M0 的单键存储迁移。
  if (!hasSaved) {
    const legacyTheme = localStorage.getItem("git4u.theme");
    if (legacyTheme === "dark" || legacyTheme === "light") settings.theme = legacyTheme;
    const legacyView = localStorage.getItem("git4u.fileView");
    if (legacyView === "list" || legacyView === "tree") settings.fileView = legacyView;
  }

  return settings;
}

export const useUiStore = defineStore("ui", () => {
  const settings = ref<UiSettings>(loadUiSettings());
  let lastUiSettings = JSON.stringify(settings.value);
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  const systemDark = ref(media.matches);
  media.addEventListener("change", (event) => {
    systemDark.value = event.matches;
  });

  const isDark = computed(
    () =>
      settings.value.theme === "dark" ||
      (settings.value.theme === "system" && systemDark.value),
  );
  const overrides = computed(() => naiveTheme(isDark.value ? "dark" : "light"));

  watch(
    settings,
    (value) => {
      const text = JSON.stringify(value);
      localStorage.setItem(UI_SETTINGS_KEY, text);
      if (text !== lastUiSettings) {
        lastUiSettings = text;
        void notifyUiSettingsChanged(value);
      }
    },
    { deep: true },
  );
  watch(isDark, (dark) => applyTheme(dark ? "dark" : "light"), { immediate: true });
  watch(() => settings.value.language, setLanguage, { immediate: true });

  function reloadSettings(payload?: unknown): void {
    // 优先采用事件里的内容；跨窗口 localStorage 可能还没刷新。
    const next =
      payload && typeof payload === "object"
        ? parseUiSettings(JSON.stringify(payload))
        : loadUiSettings();
    lastUiSettings = JSON.stringify(next);
    settings.value = next;
    localStorage.setItem(UI_SETTINGS_KEY, lastUiSettings);
  }

  function toggle(): void {
    settings.value.theme = isDark.value ? "light" : "dark";
  }

  function resetSettings(): void {
    settings.value = defaultSettings();
    localStorage.removeItem("git4u.theme");
    localStorage.removeItem("git4u.fileView");
    localStorage.setItem(UI_SETTINGS_KEY, JSON.stringify(settings.value));
  }

  return { settings, isDark, overrides, toggle, resetSettings, reloadSettings };
});

export const useRepoStore = defineStore("repo", () => {
  const repos = ref<RepoSummary[]>([]);
  const activeId = ref<string | null>(null);
  const status = shallowRef<RepoStatus | null>(null);
  const log = shallowRef<CommitSummary[]>([]);
  const branches = ref<BranchInfo[]>([]);
  const tags = ref<TagInfo[]>([]);
  const loading = ref(false);
  const hydrating = ref(true);
  /** 右侧提交栏是否滑出；顶栏 Commit 与提交面板共用。 */
  const commitOpen = ref(false);
  const lastError = ref<string | null>(null);
  /** 原始错误对象；状态栏用 lastError 文案，问题抽屉用这个还原原因。 */
  const lastErrorSource = ref<unknown>(null);
  /** repoId → 正在执行的轻量任务栈，左侧仓库列表展示最后一项。 */
  const tasks = ref<Record<string, string[]>>({});
  const settings = shallowRef<SettingsView | null>(null);

  const activeRepo = computed(() => repos.value.find((r) => r.id === activeId.value) ?? null);
  const currentBranch = computed(
    () => status.value?.head.branch ?? activeRepo.value?.head?.branch ?? "",
  );
  const stagedEntries = computed(() =>
    (status.value?.entries ?? []).filter((e) => e.staged),
  );
  const unstagedEntries = computed(() =>
    (status.value?.entries ?? []).filter(
      (e) => !e.staged && e.worktreeState !== "unmodified" && e.worktreeState !== "unmerged",
    ),
  );
  const conflictEntries = computed(() =>
    (status.value?.entries ?? []).filter((e) => e.worktreeState === "unmerged"),
  );
  const unstagedCount = computed(() => unstagedEntries.value.length);
  const stagedCount = computed(() => stagedEntries.value.length);
  const conflictCount = computed(() => conflictEntries.value.length);
  const localBranches = computed(() => branches.value.filter((b) => !b.isRemote));

  async function loadSettings(): Promise<void> {
    const id = activeId.value;
    if (!id) {
      settings.value = null;
      return;
    }
    try {
      const next = await api.settings(id);
      if (activeId.value === id) settings.value = next;
    } catch {
      // 设置读取失败不阻断主流程；设置页会展示具体错误。
    }
  }

  async function hydrate(): Promise<void> {
    hydrating.value = true;
    try {
      repos.value = await api.list();
      // 列表先渲染，各仓库的 head/status/stats 在后台补齐。
      void refreshSummaries();
      if (!activeId.value && repos.value.length > 0) {
        const first = repos.value.find((r) => r.valid);
        if (first) {
          activeId.value = first.id;
          await refreshAll(true);
          await loadSettings();
        }
      }
    } catch (error) {
      lastError.value = errorText(error);
      lastErrorSource.value = error;
    } finally {
      hydrating.value = false;
    }
  }

  async function openRepo(): Promise<"opened" | "cancelled" | "preview"> {
    if (!isTauri) return "preview";
    const path = await pickFolder();
    if (!path) return "cancelled";
    const summary = await api.open(path);
    repos.value = await api.list();
    void refreshSummaries();
    activeId.value = summary.id;
    await refreshAll(true);
    await loadSettings();
    return "opened";
  }

  /** 从 URL 克隆到用户确认的目标目录，并切换到新仓库。 */
  async function cloneRepo(url: string, dest: string): Promise<void> {
    const summary = await api.clone(url, dest);
    repos.value = await api.list();
    void refreshSummaries();
    activeId.value = summary.id;
    await refreshAll(true);
    await loadSettings();
  }

  /** 列表先出，摘要逐个补；并发 3，避免一次拉起几十个 git 进程。 */
  async function refreshSummaries(): Promise<void> {
    const ids = repos.value.map((r) => r.id);
    let cursor = 0;
    const worker = async (): Promise<void> => {
      while (cursor < ids.length) {
        const id = ids[cursor++];
        try {
          const next = await api.summary(id);
          const at = repos.value.findIndex((r) => r.id === id);
          if (at < 0) continue;
          // 活动仓库的状态由 refreshAll/refreshStatus 维护，别让慢摘要覆盖新状态，只补统计。
          if (id === activeId.value && status.value) {
            repos.value[at] = { ...repos.value[at], valid: next.valid, error: next.error, stats: next.stats };
          } else {
            repos.value[at] = next;
          }
        } catch {
          // 单个仓库读取失败不影响其余列表项。
        }
      }
    };
    await Promise.all(Array.from({ length: Math.min(3, ids.length) }, worker));
  }

  async function activate(id: string, record = true): Promise<void> {
    if (activeId.value === id && status.value) return;
    commitOpen.value = false;
    activeId.value = id;
    await refreshAll(true, record);
    await loadSettings();
  }

  function showDashboard(): void {
    activeId.value = null;
    commitOpen.value = false;
    status.value = null;
    log.value = [];
    branches.value = [];
    tags.value = [];
    settings.value = null;
  }

  async function removeRepo(id: string): Promise<void> {
    await api.remove(id);
    repos.value = repos.value.filter((r) => r.id !== id);
    if (activeId.value === id) {
      showDashboard();
      const next = repos.value.find((r) => r.valid);
      if (next) await activate(next.id, false);
    }
  }

  async function refreshAll(showSpinner = false, record = false): Promise<void> {
    const id = activeId.value;
    if (!id) return;
    await runTask(id, t("app.tasks.refresh"), async () => {
      if (showSpinner) loading.value = true;
      try {
        const next = await api.refresh(id, !record);
        if (activeId.value !== id) return;
        status.value = next.status;
        log.value = next.log;
        branches.value = next.branches.branches;
        tags.value = next.branches.tags;
        syncSummary(next.status);
        lastError.value = null;
        lastErrorSource.value = null;
      } catch (error) {
        lastError.value = errorText(error);
        lastErrorSource.value = error;
      } finally {
        loading.value = false;
      }
    });
  }

  /** watcher/polling 用的轻量刷新：只拉状态，不阻塞界面，也不写操作日志。 */
  async function refreshStatus(): Promise<void> {
    const id = activeId.value;
    if (!id) return;
    try {
      const nextStatus = await api.status(id, true);
      if (activeId.value !== id) return;
      status.value = nextStatus;
      syncSummary(nextStatus);
    } catch {
      // 轮询失败保持静默；用户主动操作时的错误才提示。
    }
  }

  /** 顶栏下拉等场景的轻量分支刷新：只拉分支/标签，不跑日志与状态。 */
  async function refreshBranches(): Promise<void> {
    const id = activeId.value;
    if (!id) return;
    try {
      const next = await api.branches(id, true);
      if (activeId.value !== id) return;
      branches.value = next.branches;
      tags.value = next.tags;
    } catch {
      // 静默：下拉框保留旧列表，用户主动操作时再报错。
    }
  }

  function syncSummary(next: RepoStatus): void {
    const repo = repos.value.find((r) => r.id === activeId.value);
    if (!repo) return;
    repo.head = next.head;
    repo.staged = next.entries.filter((e) => e.staged).length;
    repo.unstaged = next.entries.filter(
      (e) => !e.staged && e.worktreeState !== "unmodified" && e.worktreeState !== "unmerged",
    ).length;
    repo.conflicts = next.conflicts.length;
    repo.ahead = next.upstream?.ahead ?? 0;
    repo.behind = next.upstream?.behind ?? 0;
    repo.midState = next.midState;
  }

  async function stage(paths: string[]): Promise<void> {
    const id = requireActive();
    await api.stage(id, paths);
    await refreshStatus();
  }

  async function unstage(paths: string[]): Promise<void> {
    const id = requireActive();
    await api.unstage(id, paths);
    await refreshStatus();
  }

  async function commit(message: string, amend: boolean, runHooks: boolean): Promise<string> {
    const id = requireActive();
    const oid = await api.commit(id, message, amend, runHooks);
    await refreshAll(true);
    return oid;
  }

  /** 撤销最近一次提交/Amend（soft reset，保留暂存区）。 */
  async function undoLast(expectedAfter: string): Promise<boolean> {
    const id = requireActive();
    const restored = await api.undoLast(id, expectedAfter);
    await refreshAll(true);
    return restored !== null;
  }

  /** 预览（dryRun）或执行撤销到指定提交：改动保留在暂存区。 */
  async function undoTo(targetOid: string, dryRun: boolean): Promise<UndoPlan> {
    const id = requireActive();
    const plan = await api.undoTo(id, targetOid, dryRun);
    if (!dryRun) await refreshAll(true);
    return plan;
  }

  async function checkout(name: string): Promise<void> {
    const id = requireActive();
    await api.checkout(id, name);
    await refreshAll(true);
  }

  async function createBranch(
    name: string,
    start: string | null,
    checkoutAfter: boolean,
  ): Promise<void> {
    const id = requireActive();
    await api.createBranch(id, name, start, checkoutAfter);
    await refreshAll(true);
  }

  async function fetch(remote?: string | null, quiet = false): Promise<void> {
    const id = requireActive();
    await runTask(id, t("app.tasks.fetch"), () => api.fetch(id, remote, quiet));
    await refreshAll(true);
  }

  async function pull(): Promise<void> {
    const id = requireActive();
    await runTask(id, t("app.tasks.pull"), () => api.pull(id));
    await refreshAll(true);
  }

  async function pushAudit(): Promise<PushAuditReport> {
    return api.pushAudit(requireActive());
  }

  async function push(allowRisky: boolean): Promise<void> {
    const id = requireActive();
    await runTask(id, t("app.tasks.push"), async () => {
      const report = await api.pushAudit(id);
      await api.push(id, null, !report.upstream, allowRisky);
    });
    await refreshAll(true);
  }

  // 冲突处理向导（docs/16）
  async function conflictOverview(): Promise<ConflictOverview> {
    return api.conflictOverview(requireActive());
  }

  async function conflictSides(path: string): Promise<ConflictSides> {
    return api.conflictSides(requireActive(), path);
  }

  async function conflictCheck(): Promise<ConflictCheck> {
    return api.conflictCheck(requireActive());
  }

  async function conflictResolve(request: Omit<ResolveRequest, "repoId">): Promise<void> {
    await api.conflictResolve({ ...request, repoId: requireActive() });
    await refreshAll(true);
  }

  async function conflictFinish(message: string): Promise<void> {
    await api.conflictFinish(requireActive(), message);
    await refreshAll(true);
  }

  async function conflictAbort(): Promise<void> {
    await api.conflictAbort(requireActive());
    await refreshAll(true);
  }

  function requireActive(): string {
    if (!activeId.value) throw new Error(t("common.openRepoFirst"));
    return activeId.value;
  }

  function taskLabel(repoId: string): string | undefined {
    return tasks.value[repoId]?.at(-1);
  }

  /** 同一仓库的任务可能同时跑，用栈保证最后结束的那个也能正确清掉。 */
  async function runTask<T>(repoId: string, label: string, run: () => Promise<T>): Promise<T> {
    tasks.value = { ...tasks.value, [repoId]: [...(tasks.value[repoId] ?? []), label] };
    try {
      return await run();
    } finally {
      const stack = [...(tasks.value[repoId] ?? [])];
      const at = stack.lastIndexOf(label);
      if (at >= 0) stack.splice(at, 1);
      const next = { ...tasks.value };
      if (stack.length) next[repoId] = stack;
      else delete next[repoId];
      tasks.value = next;
    }
  }

  return {
    repos,
    activeId,
    status,
    log,
    branches,
    tags,
    loading,
    hydrating,
    commitOpen,
    lastError,
    lastErrorSource,
    taskLabel,
    settings,
    activeRepo,
    currentBranch,
    stagedEntries,
    unstagedEntries,
    conflictEntries,
    stagedCount,
    unstagedCount,
    conflictCount,
    localBranches,
    hydrate,
    openRepo,
    cloneRepo,
    activate,
    showDashboard,
    removeRepo,
    refreshAll,
    refreshStatus,
    refreshBranches,
    loadSettings,
    stage,
    unstage,
    commit,
    undoLast,
    undoTo,
    checkout,
    createBranch,
    fetch,
    pull,
    pushAudit,
    push,
    conflictOverview,
    conflictSides,
    conflictCheck,
    conflictResolve,
    conflictFinish,
    conflictAbort,
  };
});
