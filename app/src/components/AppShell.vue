<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { NButton, NDropdown, NModal, NPopconfirm, useMessage } from "naive-ui";
import DashboardView from "@/views/DashboardView.vue";
import ImportRepoModal from "@/components/ImportRepoModal.vue";
import { isTauri, onAiConfigChanged, onSettingsChanged, onUiSettingsChanged, openSettingsWindow } from "@/ipc";
import type { AuditFinding, PushAuditReport } from "@/ipc/types";
import { applyAiConfig } from "@/lib/ai";
import { openConflictWizard } from "@/lib/conflictWizard";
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
const auditOpen = ref(false);
const importOpen = ref(false);
const auditReport = ref<PushAuditReport | null>(null);
const auditHasBlockers = computed(() => (auditReport.value?.blockers.length ?? 0) > 0);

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
    const report = await repo.pushAudit();
    auditReport.value = report;
    if (!report.blockers.length && !report.warnings.length) {
      await repo.push(false);
      message.success(t("app.pushed"));
    } else {
      auditOpen.value = true;
    }
  } catch (error) {
    report(error);
  } finally {
    syncBusy.value = false;
  }
}

async function confirmPush(): Promise<void> {
  const ok = await syncAction(t("app.pushed"), () => repo.push(true));
  if (ok) auditOpen.value = false;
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
  if (!summary.stats) return "gray";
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
        <n-button size="small" quaternary :disabled="syncBusy" @click="doPull">{{ t("app.pull") }}</n-button>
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
              ⚠{{ item.conflicts }}
            </span>
            <span v-else-if="item.staged + item.unstaged" class="fstat">
              ●{{ item.staged + item.unstaged }}
            </span>
            <span v-else-if="item.ahead" class="fstat">↑ {{ item.ahead }}</span>
            <span v-else-if="item.behind" class="fstat">↓ {{ item.behind }}</span>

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

    <n-modal
      v-model:show="auditOpen"
      preset="card"
      :title="t('audit.title')"
      style="width: min(620px, 92vw)"
    >
      <div v-if="auditReport" class="audit-body">
        <div class="faint small">
          {{ t("audit.branch") }} <b>{{ auditReport.branch }}</b>
          <template v-if="auditReport.upstream"> · {{ t("audit.upstream") }} {{ auditReport.upstream }}</template>
          · ↑ {{ auditReport.ahead }} / ↓ {{ auditReport.behind }}
        </div>

        <div v-if="auditReport.blockers.length" class="audit-group block">
          <b>{{ t("audit.needsConfirm") }}</b>
          <ul>
            <li v-for="(item, index) in auditReport.blockers" :key="`b${index}`">
              {{ auditText(item) }}
              <span v-if="item.path && item.kind !== 'largeFile'" class="faint"> · {{ item.path }}</span>
            </li>
          </ul>
        </div>

        <div v-if="auditReport.warnings.length" class="audit-group warn">
          <b>{{ t("audit.warnings") }}</b>
          <ul>
            <li v-for="(item, index) in auditReport.warnings" :key="`w${index}`">
              {{ auditText(item) }}
              <span v-if="item.path && item.kind !== 'largeFile'" class="faint"> · {{ item.path }}</span>
            </li>
          </ul>
        </div>

        <div v-if="!auditReport.blockers.length && !auditReport.warnings.length" class="faint small">
          {{ t("audit.passed") }}
        </div>
      </div>
      <template #footer>
        <div class="audit-foot">
          <span class="grow"></span>
          <n-button size="small" @click="auditOpen = false">{{ t("common.cancel") }}</n-button>
          <n-button size="small" type="primary" :loading="syncBusy" @click="confirmPush">
            {{ auditHasBlockers ? t("audit.pushAnyway") : t("audit.push") }}
          </n-button>
        </div>
      </template>
    </n-modal>

    <ImportRepoModal v-model:show="importOpen" @cloned="onCloned" />
  </div>
</template>

<style scoped>
.audit-body {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.audit-group {
  border-left: 3px solid var(--border);
  padding-left: 10px;
}
.audit-group.block {
  border-color: var(--error);
}
.audit-group.warn {
  border-color: var(--warning);
}
.audit-group ul {
  margin: 6px 0 0;
  padding-left: 18px;
  font-size: 12.5px;
  line-height: 1.7;
}
.audit-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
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
