<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { NButton, NDropdown, NModal, NPopconfirm, useMessage } from "naive-ui";
import DashboardView from "@/views/DashboardView.vue";
import ImportRepoModal from "@/components/ImportRepoModal.vue";
import OnboardingWizard from "@/components/OnboardingWizard.vue";
import { api, isTauri, onAiConfigChanged, onSettingsChanged, onUiSettingsChanged, openSettingsWindow } from "@/ipc";
import type { AuditFinding, CommitDetail, CommitSummary, PushAuditReport } from "@/ipc/types";
import { applyAiConfig } from "@/lib/ai";
import { openConflictWizard } from "@/lib/conflictWizard";
import { relativeTime } from "@/lib/format";
import { midStateLabel, t, type MessageKey } from "@/lib/i18n";
import { openProblems, problemCount, useProblemReporter } from "@/lib/problems";
import { useRepoStore, useUiStore } from "@/stores/repo";

const repo = useRepoStore();
const ui = useUiStore();
const route = useRoute();
const router = useRouter();
const message = useMessage();
const report = useProblemReporter();

const isSettings = computed(() => route.path === "/settings");
const showDashboard = computed(
  () =>
    !isSettings.value &&
    (route.path === "/dashboard" || (!repo.activeId && route.path !== "/logs")),
);
const workspaceCount = computed(() => repo.stagedCount + repo.unstagedCount);
const branchCount = computed(() => repo.localBranches.length);
const branchLoading = ref(false);
const branchOptions = computed(() => {
  if (!repo.localBranches.length) {
    return [
      {
        key: "__empty",
        label: branchLoading.value ? t("common.loading") : t("branches.none"),
        disabled: true,
      },
    ];
  }
  return repo.localBranches.map((branch) => ({
    key: branch.fullName,
    label: `${branch.isCurrent ? "✓ " : ""}${branch.name}`,
  }));
});

/** 打开下拉框时再拉一次分支，避免启动时分支列表还没加载完就点开是空的。 */
async function onBranchDropdown(show: boolean): Promise<void> {
  if (!show || !repo.activeId) return;
  branchLoading.value = true;
  try {
    await repo.refreshBranches();
  } finally {
    branchLoading.value = false;
  }
}
const rescueLabel = computed(() => {
  if (problemCount.value) return t("problem.count", { n: problemCount.value });
  if (repo.status?.midState) return midStateLabel(repo.status.midState);
  return t("app.noActiveScene");
});

let timer: ReturnType<typeof setInterval> | undefined;
let autoFetchTimer: ReturnType<typeof setInterval> | undefined;
let settingsTimer: ReturnType<typeof setInterval> | undefined;
let unlistenSettings: (() => void) | undefined;
let unlistenUiSettings: (() => void) | undefined;
let unlistenAi: (() => void) | undefined;

const syncBusy = ref(false);
const pushOpen = ref(false);
const importOpen = ref(false);
const auditReport = ref<PushAuditReport | null>(null);
const auditHasBlockers = computed(() => (auditReport.value?.blockers.length ?? 0) > 0);
/** 本次推送会传输的本地提交；推送前全屏展示给用户确认。 */
const pushCommits = computed(() => repo.log.filter((commit) => !commit.pushed));
const pushSelectedOid = ref<string | null>(null);
const pushDetail = shallowRef<CommitDetail | null>(null);
const pushDetailLoading = ref(false);

async function loadPushDetail(): Promise<void> {
  const oid = pushSelectedOid.value;
  const repoId = repo.activeId;
  if (!oid || !repoId) {
    pushDetail.value = null;
    return;
  }
  pushDetailLoading.value = true;
  try {
    const detail = await api.detail(repoId, oid);
    if (pushSelectedOid.value === oid) pushDetail.value = detail;
  } catch (error) {
    if (pushSelectedOid.value === oid) {
      pushDetail.value = null;
      report(error);
    }
  } finally {
    if (pushSelectedOid.value === oid) pushDetailLoading.value = false;
  }
}

function selectPushCommit(commit: CommitSummary): void {
  if (pushSelectedOid.value === commit.oid) return;
  pushSelectedOid.value = commit.oid;
  void loadPushDetail();
}

watch([pushOpen, pushCommits], ([open, list]) => {
  if (!open) {
    pushSelectedOid.value = null;
    pushDetail.value = null;
    pushDetailLoading.value = false;
    return;
  }
  if (pushSelectedOid.value && list.some((commit) => commit.oid === pushSelectedOid.value)) {
    return;
  }
  pushSelectedOid.value = list[0]?.oid ?? null;
  if (pushSelectedOid.value) void loadPushDetail();
  else pushDetail.value = null;
});

function pushFileLetter(change: string): string {
  if (change === "added") return "A";
  if (change === "deleted") return "D";
  if (change === "renamed") return "R";
  if (change === "copied") return "C";
  return "M";
}

const ONBOARDING_KEY = "git4u.onboarded";
const onboardingOpen = ref(localStorage.getItem(ONBOARDING_KEY) !== "1");

function setOnboardingOpen(value: boolean): void {
  onboardingOpen.value = value;
  if (!value) localStorage.setItem(ONBOARDING_KEY, "1");
}

const SECRET_AUDIT_KEYS: Record<string, MessageKey> = {
  privateKey: "audit.secret.privateKey",
  awsKey: "audit.secret.awsKey",
  githubToken: "audit.secret.githubToken",
  slackToken: "audit.secret.slackToken",
  secretAssignment: "audit.secret.secretAssignment",
};

function auditText(item: AuditFinding): string {
  const report = auditReport.value;
  if (item.kind === "behind") return t("audit.behind", { n: report?.behind ?? 0 });
  if (item.kind === "protectedBranch") {
    return t("audit.protected", { branch: report?.branch ?? "" });
  }
  if (item.kind === "largeFile") {
    return t("audit.largeFile", { path: item.path ?? "", size: item.detail });
  }
  const key = SECRET_AUDIT_KEYS[item.kind];
  return key ? t(key) : item.detail;
}


async function syncAction(label: string, action: () => Promise<void>): Promise<boolean> {
  if (syncBusy.value) return false;
  syncBusy.value = true;
  try {
    await action();
    message.success(label);
    return true;
  } catch (error) {
    report(error);
    return false;
  } finally {
    syncBusy.value = false;
  }
}

async function doFetch(): Promise<void> {
  await syncAction(t("app.fetchDone"), () => repo.fetch());
}

async function doPull(): Promise<void> {
  const ok = await syncAction(t("app.pullDone"), () => repo.pull());
  // 拉取与远端改动撞车时自动弹出冲突向导（入口 1 / 4）。
  if (ok && repo.conflictCount > 0) openConflictWizard();
}

async function toggleCommit(): Promise<void> {
  if (!repo.activeId) return;
  if (route.path === "/workspace" && repo.commitOpen) {
    repo.commitOpen = false;
    return;
  }
  if (route.path !== "/workspace") await router.push("/workspace");
  repo.commitOpen = true;
}

async function pickBranch(key: string | number): Promise<void> {
  if (key === "__empty") return;
  const branch = repo.localBranches.find((b) => b.fullName === key);
  if (!branch || branch.isCurrent) return;
  await syncAction(t("branches.checkedOut", { name: branch.name }), () =>
    repo.checkout(branch.name),
  );
}

async function doPush(): Promise<void> {
  if (syncBusy.value) return;
  syncBusy.value = true;
  try {
    // 无论审计是否通过，都先全屏展示要推送的提交，用户确认后才真正推送。
    auditReport.value = await repo.pushAudit();
    pushOpen.value = true;
  } catch (error) {
    report(error);
  } finally {
    syncBusy.value = false;
  }
}

async function confirmPush(): Promise<void> {
  const ok = await syncAction(t("app.pushed"), () => repo.push(auditHasBlockers.value));
  if (ok) pushOpen.value = false;
}

function startPolling(): void {
  if (timer) clearInterval(timer);
  timer = undefined;
  const interval = ui.settings.refreshInterval;
  if (interval <= 0) return;
  timer = setInterval(() => {
    if (document.visibilityState === "visible" && repo.activeId) {
      void repo.refreshStatus();
    }
  }, interval);
}

async function openSettings(): Promise<void> {
  try {
    const opened = await openSettingsWindow(repo.activeId);
    if (!opened) void router.push("/settings");
  } catch (error) {
    report(error);
  }
}

function onKeydown(event: KeyboardEvent): void {
  if ((event.ctrlKey || event.metaKey) && event.key === ",") {
    event.preventDefault();
    void openSettings();
  }
}

function startAutoFetch(): void {
  if (autoFetchTimer) clearInterval(autoFetchTimer);
  autoFetchTimer = undefined;
  const current = repo.settings?.effective;
  if (!current?.autoFetch) return;
  const interval = Math.max(1, current.autoFetchMinutes) * 60_000;
  autoFetchTimer = setInterval(() => {
    if (document.visibilityState !== "visible" || !repo.activeId || syncBusy.value) return;
    void repo.fetch(undefined, true).catch(() => {
      // 后台 Fetch 失败保持静默；下次手动操作会展示错误。
    });
  }, interval);
}

watch(
  () => [
    repo.settings?.effective.autoFetch,
    repo.settings?.effective.autoFetchMinutes,
  ],
  startAutoFetch,
  { immediate: true },
);

watch(() => ui.settings.refreshInterval, startPolling);

// 后台/自动刷新失败也要进问题抽屉，否则状态栏有红字但抽屉是空的。
watch(
  () => repo.lastErrorSource,
  (error) => {
    if (error) report(error);
  },
);

async function refresh(): Promise<void> {
  await repo.refreshAll(true, true);
}

onMounted(async () => {
  await repo.hydrate();
  startPolling();
  startAutoFetch();
  settingsTimer = setInterval(() => void repo.loadSettings(), 30_000);
  try {
    unlistenSettings = await onSettingsChanged(() => void repo.loadSettings());
  } catch {
    // 事件监听失败不影响 30s 轮询兜底。
  }
  try {
    unlistenUiSettings = await onUiSettingsChanged((next) => ui.reloadSettings(next));
  } catch {
    // 浏览器预览没有跨窗口事件。
  }
  try {
    unlistenAi = await onAiConfigChanged(applyAiConfig);
  } catch {
    // 浏览器预览没有跨窗口事件。
  }
  window.addEventListener("keydown", onKeydown);
  // 冲突向导收尾后的「去推送」引导。
  window.addEventListener("g4u:push-request", onPushRequest);
});

function onPushRequest(): void {
  void doPush();
}

onBeforeUnmount(() => {
  if (timer) clearInterval(timer);
  if (autoFetchTimer) clearInterval(autoFetchTimer);
  if (settingsTimer) clearInterval(settingsTimer);
  unlistenSettings?.();
  unlistenUiSettings?.();
  unlistenAi?.();
  window.removeEventListener("keydown", onKeydown);
  window.removeEventListener("g4u:push-request", onPushRequest);
});

function dotClass(id: string): string {
  const summary = repo.repos.find((r) => r.id === id);
  if (!summary || !summary.valid) return "gray";
  if (!summary.stats && !(id === repo.activeId && repo.status)) return "gray";
  if (summary.conflicts > 0) return "r";
  if (summary.midState) return "y";
  if (summary.staged + summary.unstaged > 0) return "y";
  return "g";
}

async function openRepo(): Promise<void> {
  try {
    const result = await repo.openRepo();
    if (result === "preview") {
      message.info(t("app.previewOnly"), {
        duration: 5000,
      });
    } else if (result === "opened") {
      message.success(t("app.repoOpened"));
      void router.push("/workspace");
    }
  } catch (error) {
    report(error);
  }
}

async function enterRepo(id: string): Promise<void> {
  await repo.activate(id);
  if (route.path === "/dashboard") void router.push("/workspace");
}

/** 从 URL 导入成功：仪表盘不会自动换成仓库页，需要显式跳转。 */
function onCloned(): void {
  if (route.path === "/dashboard") void router.push("/workspace");
}

/** 没有活动仓库时，仓库页签不可用（仪表盘与仓库卡片仍可打开仓库）。 */
function guardNav(event: MouseEvent): void {
  if (!repo.activeId) event.preventDefault();
}

async function removeRepo(id: string): Promise<void> {
  try {
    await repo.removeRepo(id);
    message.success(t("app.repoRemoved"));
  } catch (error) {
    report(error);
  }
}
</script>

<template>
  <div class="app">
    <header class="topbar">
      <button class="brand" :title="t('nav.dashboardTitle')" @click="router.push('/dashboard')">Git4U</button>

      <template v-if="repo.activeRepo">
        <span class="badge b-blue" :title="repo.activeRepo.path">{{ repo.activeRepo.name }}</span>
        <n-dropdown
          trigger="click"
          placement="bottom-start"
          :options="branchOptions"
          @select="pickBranch"
          @update:show="onBranchDropdown"
        >
          <button
            type="button"
            class="badge b-green branch-chip"
            :title="t('nav.branchChipTitle')"
          >
            ⎇ {{ repo.currentBranch || t("nav.detachedHead") }} ▾
          </button>
        </n-dropdown>
        <span v-if="repo.activeRepo.ahead" class="badge b-blue">↑ {{ repo.activeRepo.ahead }}</span>
        <span v-if="repo.activeRepo.behind" class="badge b-purple">↓ {{ repo.activeRepo.behind }}</span>
        <span v-if="repo.status?.midState" class="badge b-yellow">⟳ {{ midStateLabel(repo.status.midState) }}</span>
      </template>
      <span v-else class="badge plain">{{ t("nav.dashboard") }}</span>

      <nav class="topnav">
        <router-link class="navitem" :class="{ active: showDashboard }" to="/dashboard">
          {{ t("nav.dashboard") }}
        </router-link>
        <router-link
          class="navitem"
          :class="{
            active: !showDashboard && route.path === '/workspace',
            disabled: !repo.activeId,
          }"
          to="/workspace"
          @click="guardNav"
        >
          {{ t("nav.workspace") }}<span class="n">{{ workspaceCount }}</span>
        </router-link>
        <router-link
          class="navitem"
          :class="{
            active: !showDashboard && route.path === '/history',
            disabled: !repo.activeId,
          }"
          to="/history"
          @click="guardNav"
        >
          {{ t("nav.history") }}
        </router-link>
        <router-link
          class="navitem"
          :class="{
            active: !showDashboard && route.path === '/branches',
            disabled: !repo.activeId,
          }"
          to="/branches"
          @click="guardNav"
          :title="t('nav.branchesTitle')"
        >
          {{ t("nav.branches") }}<span class="n">{{ branchCount }}</span>
        </router-link>
        <router-link
          class="navitem"
          :class="{
            active: !showDashboard && route.path === '/tools',
            disabled: !repo.activeId,
          }"
          to="/tools"
          @click="guardNav"
          :title="t('nav.toolsTitle')"
        >
          {{ t("nav.tools") }}
        </router-link>
        <router-link
          class="navitem"
          :class="{ active: !showDashboard && route.path === '/logs' }"
          to="/logs"
          :title="t('nav.logsTitle')"
        >
          {{ t("nav.logs") }}
        </router-link>
        <button
          type="button"
          class="navitem"
          :class="{ active: isSettings }"
          :title="t('nav.settingsTitle')"
          @click="openSettings"
        >
          {{ t("nav.settings") }}
        </button>
      </nav>

      <span class="grow"></span>

      <n-button v-if="repo.activeRepo" size="small" quaternary :title="t('app.refreshTitle')" @click="refresh">
        ⟳
      </n-button>
      <template v-if="repo.activeRepo">
        <n-button size="small" quaternary @click="toggleCommit">
          {{ t("app.commit") }}<span v-if="repo.stagedCount" class="n">{{ repo.stagedCount }}</span>
        </n-button>
        <n-button size="small" quaternary :disabled="syncBusy" @click="doFetch">{{ t("app.fetch") }}</n-button>
        <n-button size="small" quaternary :disabled="syncBusy" @click="doPull">
          {{ t("app.pull") }}<span v-if="repo.activeRepo?.behind" class="n">{{ repo.activeRepo.behind }}</span>
        </n-button>
        <n-button size="small" quaternary :disabled="syncBusy" @click="doPush">
          {{ t("app.push") }}<span v-if="repo.activeRepo?.ahead" class="n">{{ repo.activeRepo.ahead }}</span>
        </n-button>
      </template>
      <n-button size="small" quaternary :title="ui.isDark ? t('app.toLight') : t('app.toDark')" @click="ui.toggle()">
        {{ ui.isDark ? "☀" : "☾" }}
      </n-button>
      <n-button size="small" type="primary" @click="openRepo">{{ t("app.openRepo") }}</n-button>
    </header>

    <div class="body">
      <nav v-if="!isSettings" class="sidebar">
        <div class="rtree">
          <div class="grp">{{ t("app.openedCount", { n: repo.repos.length }) }}</div>
          <div
            v-for="item in repo.repos"
            :key="item.id"
            class="ri"
            :class="{ active: item.id === repo.activeId }"
            :title="item.path"
            @click="enterRepo(item.id)"
          >
            <span class="dot" :class="dotClass(item.id)"></span>
            <span class="rmeta">
              <span class="name">{{ item.name }}</span>
              <span
                v-if="repo.taskLabel(item.id)"
                class="rbranch task"
                :title="repo.taskLabel(item.id)"
              >
                ⟳ {{ repo.taskLabel(item.id) }}
              </span>
              <span
                v-else-if="item.valid"
                class="rbranch"
                :title="item.head?.branch ?? t('nav.detachedHead')"
              >
                ⎇ {{ item.head?.branch ?? t("nav.detachedHead") }}
              </span>
            </span>
            <span v-if="!item.valid" class="fstat">⚠</span>
            <span v-else-if="item.conflicts" class="fstat" style="color: var(--error)">
              <svg viewBox="0 0 12 12" aria-hidden="true">
                <circle cx="6" cy="6" r="4.5" />
                <path d="M6 3.4v3.2" />
                <circle cx="6" cy="8.5" r="0.5" fill="currentColor" stroke="none" />
              </svg>
              {{ item.conflicts }}
            </span>
            <span v-else-if="item.staged + item.unstaged" class="fstat">
              <svg viewBox="0 0 12 12" aria-hidden="true">
                <path d="M7.8 2.2l2 2L4.3 9.7l-2.4.4.4-2.4z" />
              </svg>
              {{ item.staged + item.unstaged }}
            </span>
            <span v-else-if="item.ahead" class="fstat">
              <svg viewBox="0 0 12 12" aria-hidden="true">
                <path d="M6 9.5V2.5M3 5.5l3-3 3 3" />
              </svg>
              {{ item.ahead }}
            </span>
            <span v-else-if="item.behind" class="fstat">
              <svg viewBox="0 0 12 12" aria-hidden="true">
                <path d="M6 2.5v7M3 6.5l3 3 3-3" />
              </svg>
              {{ item.behind }}
            </span>

            <n-popconfirm
              @positive-click="removeRepo(item.id)"
              :positive-text="t('common.remove')"
              :negative-text="t('common.cancel')"
            >
              <template #trigger>
                <button class="remove" :title="t('app.removeFromList')" @click.stop>×</button>
              </template>
              {{ t("app.removeConfirm", { name: item.name }) }}
            </n-popconfirm>
          </div>
          <div v-if="!repo.repos.length" class="empty-tip">
            {{ t("app.noRepos") }}
          </div>
        </div>
        <div class="sidebar-foot">
          <n-button size="small" block @click="openRepo">{{ t("app.openLocalRepo") }}</n-button>
          <n-button size="small" block quaternary class="mt8" @click="importOpen = true">
            {{ t("app.importRepo") }}
          </n-button>
        </div>
      </nav>

      <main class="main">
        <template v-if="!showDashboard">
          <div v-if="!isSettings && repo.status?.midState" class="banner warn">
            <span>⚠</span>
            <span>
              {{ t("app.midStateBanner", { state: midStateLabel(repo.status.midState) }) }}
            </span>
            <span class="grow"></span>
            <n-button size="tiny" type="primary" @click="openConflictWizard">
              {{ t("app.midStateContinue") }}
            </n-button>
            <n-button size="tiny" @click="openProblems">{{ t("problem.open") }}</n-button>
          </div>

          <div class="content">
            <router-view v-if="isSettings || route.path === '/logs' || repo.status" />
            <div v-else class="empty">
              <div class="big">◌</div>
              <p>{{ repo.lastError || t("app.loadingStatus") }}</p>
            </div>
          </div>
        </template>

        <DashboardView v-else />
      </main>
    </div>

    <footer class="statusbar">
      <button class="cell rescue" :title="t('problem.title')" @click="openProblems">
        <span v-if="repo.lastError" style="color: var(--error)">⚠ {{ repo.lastError }}</span>
        <template v-else>🛟 {{ rescueLabel }}</template>
      </button>
      <span class="grow"></span>
      <template v-if="repo.activeRepo">
        <span class="cell">
          {{ t("app.statusCounts", { unstaged: repo.unstagedCount, staged: repo.stagedCount, conflicts: repo.conflictCount }) }}
        </span>
        <span class="cell">
          {{ repo.currentBranch }}
          <template v-if="repo.activeRepo.ahead">↑ {{ repo.activeRepo.ahead }}</template>
          <template v-if="repo.activeRepo.behind">↓ {{ repo.activeRepo.behind }}</template>
        </span>
      </template>
      <span class="cell">{{ isTauri ? t("app.systemEngine") : t("app.designPreview") }}</span>
    </footer>

    <n-modal v-model:show="pushOpen" :mask-closable="false">
      <div class="push-screen">
        <header class="push-head">
          <div>
            <h2>{{ t("audit.title") }}</h2>
            <p class="faint small">{{ t("audit.subtitle") }}</p>
          </div>
          <span class="grow"></span>
          <n-button size="small" quaternary :title="t('common.close')" @click="pushOpen = false">
            ✕
          </n-button>
        </header>

        <div v-if="auditReport" class="push-meta">
          <span class="badge b-green">⎇ {{ auditReport.branch }}</span>
          <span v-if="auditReport.upstream" class="badge b-purple">{{ auditReport.upstream }}</span>
          <span v-else class="faint small">
            {{ t("audit.firstPush", { branch: auditReport.branch }) }}
          </span>
          <span v-if="auditReport.ahead" class="badge b-blue">↑ {{ auditReport.ahead }}</span>
          <span v-if="auditReport.behind" class="badge b-purple">↓ {{ auditReport.behind }}</span>
        </div>

        <div v-if="auditReport" class="push-main">
          <section class="push-commits">
            <div class="push-section">
              <b>{{ t("audit.commits") }}</b>
              <span class="badge plain">{{ pushCommits.length }}</span>
            </div>
            <div class="push-scroll">
              <div v-if="!pushCommits.length" class="faint small push-empty">
                {{ t("audit.noCommits") }}
              </div>
              <div
                v-for="commit in pushCommits"
                :key="commit.oid"
                class="commit-row"
                :class="{ selected: commit.oid === pushSelectedOid }"
                @click="selectPushCommit(commit)"
              >
                <span class="chash" :title="commit.oid">{{ commit.shortOid }}</span>
                <span class="grow ellipsis" :title="commit.summary">{{ commit.summary }}</span>
                <span class="faint small nowrap">{{ commit.authorName }}</span>
                <span class="time" :title="new Date(commit.committedAt * 1000).toLocaleString()">
                  {{ relativeTime(commit.committedAt) }}
                </span>
              </div>
            </div>
          </section>

          <aside class="push-detail">
            <div v-if="pushDetailLoading" class="faint small">{{ t("history.loadingDetail") }}</div>
            <template v-else-if="pushDetail">
              <div class="row mb8">
                <span class="chash">{{ pushDetail.commit.shortOid }}</span>
                <span class="right time">
                  {{ new Date(pushDetail.commit.committedAt * 1000).toLocaleString() }}
                </span>
              </div>
              <h3 style="margin-top: 0">{{ pushDetail.commit.summary }}</h3>
              <p v-if="pushDetail.body" class="muted small" style="white-space: pre-wrap">
                {{ pushDetail.body }}
              </p>
              <dl class="kv">
                <dt>{{ t("history.author") }}</dt>
                <dd>{{ pushDetail.commit.authorName }} &lt;{{ pushDetail.commit.authorEmail }}&gt;</dd>
                <dt>{{ t("history.commit") }}</dt>
                <dd class="mono" style="font-size: 11.5px">{{ pushDetail.commit.oid }}</dd>
                <dt>{{ t("history.changes") }}</dt>
                <dd>
                  {{ t("history.files", { n: pushDetail.files.length }) }}
                  <span class="fstat">
                    <span class="add">+{{ pushDetail.files.reduce((s, f) => s + f.additions, 0) }}</span>
                    <span class="del">−{{ pushDetail.files.reduce((s, f) => s + f.deletions, 0) }}</span>
                  </span>
                </dd>
              </dl>
              <h3>{{ t("history.changedFiles") }}</h3>
              <div class="detail-files push-detail-files">
                <div v-for="file in pushDetail.files" :key="file.path" class="fitem">
                  <span
                    class="ficon"
                    :class="pushFileLetter(file.change) === 'A' ? 'a' : pushFileLetter(file.change) === 'D' ? 'd' : 'm'"
                  >
                    {{ pushFileLetter(file.change) }}
                  </span>
                  <span class="fname grow ellipsis" :title="file.path">{{ file.path }}</span>
                  <span class="fstat">
                    <span v-if="file.additions" class="add">+{{ file.additions }}</span>
                    <span v-if="file.deletions" class="del">−{{ file.deletions }}</span>
                  </span>
                </div>
                <div v-if="!pushDetail.files.length" class="faint small" style="padding: 8px 10px">
                  {{ t("history.noFiles") }}
                </div>
              </div>
            </template>
            <div v-else class="faint small">{{ t("history.pickCommit") }}</div>
          </aside>
        </div>

        <footer class="push-foot">
          <div v-if="auditReport" class="push-audit-hint">
            <template v-if="auditReport.blockers.length">
              <span class="audit-label block">{{ t("audit.needsConfirm") }}</span>
              <span v-for="(item, index) in auditReport.blockers" :key="`b${index}`" class="audit-item">
                {{ auditText(item) }}
                <span v-if="item.path && item.kind !== 'largeFile'" class="faint"> · {{ item.path }}</span>
              </span>
            </template>
            <template v-if="auditReport.warnings.length">
              <span class="audit-label warn">{{ t("audit.warnings") }}</span>
              <span v-for="(item, index) in auditReport.warnings" :key="`w${index}`" class="audit-item">
                {{ auditText(item) }}
                <span v-if="item.path && item.kind !== 'largeFile'" class="faint"> · {{ item.path }}</span>
              </span>
            </template>
            <span
              v-if="!auditReport.blockers.length && !auditReport.warnings.length"
              class="faint small"
            >
              {{ t("audit.passed") }}
            </span>
          </div>
          <div class="push-actions">
            <n-button size="small" @click="pushOpen = false">{{ t("common.cancel") }}</n-button>
            <n-button size="small" type="primary" :loading="syncBusy" @click="confirmPush">
              {{ auditHasBlockers ? t("audit.pushAnyway") : t("audit.push") }}
            </n-button>
          </div>
        </footer>
      </div>
    </n-modal>

    <ImportRepoModal v-model:show="importOpen" @cloned="onCloned" />

    <OnboardingWizard :show="onboardingOpen" @update:show="setOnboardingOpen" />
  </div>
</template>

<style scoped>
/* 推送确认：占满整个窗口，提交列表自己滚动。 */
.push-screen {
  display: flex;
  flex-direction: column;
  width: 100vw;
  height: 100vh;
  background: var(--bg);
  color: var(--text);
}
.push-head {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  padding: 16px 20px;
  border-bottom: 1px solid var(--border);
  background: var(--bg-panel);
  flex: none;
}
.push-head h2 {
  font-size: 16px;
  margin-bottom: 4px;
}
.push-meta {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  padding: 10px 20px;
  border-bottom: 1px solid var(--border);
  flex: none;
}
.push-main {
  flex: 1;
  display: flex;
  min-height: 0;
}
.push-commits {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
}
.push-section {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 20px;
  border-bottom: 1px solid var(--border);
  background: var(--bg-panel);
  flex: none;
  font-size: 12.5px;
}
.push-scroll {
  flex: 1;
  overflow: auto;
  min-height: 0;
}
.push-empty {
  padding: 24px 20px;
}
.push-scroll .commit-row {
  cursor: pointer;
}
.push-detail {
  width: min(520px, 42vw);
  flex: none;
  overflow: auto;
  padding: 14px 16px;
  border-left: 1px solid var(--border);
  background: var(--bg-panel);
  min-height: 0;
}
.push-detail h3 {
  font-size: 13px;
  margin: 12px 0 6px;
}
.push-detail-files {
  max-height: 45vh;
}
.push-foot {
  display: flex;
  align-items: flex-end;
  gap: 12px;
  padding: 12px 20px;
  border-top: 1px solid var(--border);
  background: var(--bg-panel);
  flex: none;
}
.push-audit-hint {
  flex: 1;
  min-width: 0;
  max-height: 76px;
  overflow: auto;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px 10px;
  font-size: 12px;
  line-height: 1.6;
}
.audit-label {
  font-weight: 600;
  font-size: 11px;
  padding: 0 6px;
  border: 1px solid currentColor;
  border-radius: 3px;
}
.audit-label.block {
  color: var(--error);
}
.audit-label.warn {
  color: var(--warning);
}
.audit-item {
  color: var(--text-muted);
}
.push-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: none;
  margin-left: auto;
}
.rescue {
  border: none;
  background: none;
  padding: 0;
  font: inherit;
  color: inherit;
  cursor: pointer;
}
.rescue:hover {
  color: var(--text);
}
</style>
