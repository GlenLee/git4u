<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { NButton, NCheckbox, NInput, NPopconfirm, useMessage } from "naive-ui";
import { api } from "@/ipc";
import type { ActivityEntry } from "@/ipc/types";
import { errorTitle, localeTag, t, type MessageKey } from "@/lib/i18n";
import { useProblemReporter } from "@/lib/problems";
import { useRepoStore } from "@/stores/repo";

const store = useRepoStore();
const message = useMessage();
const report = useProblemReporter();

const entries = ref<ActivityEntry[]>([]);
const loading = ref(false);
const search = ref("");
const onlyFailed = ref(false);

const opKeys: Record<string, MessageKey> = {
  open: "logs.op.open",
  clone: "logs.op.clone",
  remove: "logs.op.remove",
  refresh: "logs.op.refresh",
  status: "logs.op.status",
  log: "logs.op.log",
  branches: "logs.op.branches",
  diff: "logs.op.diff",
  "gitignore.read": "logs.op.gitignore.read",
  "gitignore.write": "logs.op.gitignore.write",
  files: "logs.op.files",
  preview: "logs.op.preview",
  tree: "logs.op.tree",
  refPreview: "logs.op.refPreview",
  image: "logs.op.image",
  imageDiff: "logs.op.imageDiff",
  large: "logs.op.large",
  backups: "logs.op.backups",
  ignore: "logs.op.ignore",
  eol: "logs.op.eol",
  objects: "logs.op.objects",
  fsck: "logs.op.fsck",
  reflog: "logs.op.reflog",
  locks: "logs.op.locks",
  env: "logs.op.env",
  secrets: "logs.op.secrets",
  commitDetail: "logs.op.commitDetail",
  stage: "logs.op.stage",
  unstage: "logs.op.unstage",
  commit: "logs.op.commit",
  undoLast: "logs.op.undoLast",
  undoTo: "logs.op.undoTo",
  checkout: "logs.op.checkout",
  branchCreate: "logs.op.branchCreate",
  remotes: "logs.op.remotes",
  fetch: "logs.op.fetch",
  pull: "logs.op.pull",
  pushAudit: "logs.op.pushAudit",
  push: "logs.op.push",
  credentialValidate: "logs.op.credentialValidate",
  cleanupBackups: "logs.op.cleanupBackups",
};

function opLabel(code: string): string {
  return opKeys[code] ? t(opKeys[code]) : code;
}

function errorText(entry: ActivityEntry): string {
  if (entry.errorKind) return errorTitle(entry.errorKind) ?? t("common.operationFailed");
  return t("common.operationFailed");
}

function repoLabel(entry: ActivityEntry): string {
  const known = store.repos.find((repo) => repo.id === entry.repoId);
  return known?.name ?? entry.repoPath ?? "—";
}

function timeText(at: number): string {
  return new Date(at).toLocaleString(localeTag(), { hour12: false });
}

const filtered = computed(() => {
  const query = search.value.trim().toLowerCase();
  return entries.value.filter((entry) => {
    if (onlyFailed.value && entry.success) return false;
    if (!query) return true;
    const text = [
      opLabel(entry.feature),
      entry.feature,
      repoLabel(entry),
      entry.error ?? "",
      ...entry.commands.map((command) => command.command),
    ]
      .join("\n")
      .toLowerCase();
    return text.includes(query);
  });
});

async function load(): Promise<void> {
  loading.value = true;
  try {
    entries.value = await api.activity(300);
  } catch (error) {
    report(error);
  } finally {
    loading.value = false;
  }
}

async function clear(): Promise<void> {
  try {
    await api.clearActivity();
    entries.value = [];
    message.success(t("logs.cleared"));
  } catch (error) {
    report(error);
  }
}

async function copyCommands(entry: ActivityEntry): Promise<void> {
  try {
    await navigator.clipboard.writeText(entry.commands.map((command) => command.command).join("\n"));
    message.success(t("common.copied"));
  } catch {
    message.warning(t("common.copyFailed"));
  }
}

onMounted(load);
</script>

<template>
  <div class="logs">
    <div class="loghead">
      <div>
        <h2>{{ t("logs.title") }}</h2>
        <p class="faint small">{{ t("logs.subtitle") }}</p>
      </div>
      <span class="grow"></span>
      <span class="badge plain">{{ t("logs.count", { n: filtered.length }) }}</span>
      <n-button size="small" @click="load">{{ t("common.refresh") }}</n-button>
      <n-popconfirm @positive-click="clear">
        <template #trigger>
          <n-button size="small" quaternary>{{ t("logs.clear") }}</n-button>
        </template>
        {{ t("logs.clearConfirm") }}
      </n-popconfirm>
    </div>

    <div class="logfilters">
      <n-input
        v-model:value="search"
        clearable
        :placeholder="t('logs.search')"
        style="max-width: 420px"
      />
      <n-checkbox v-model:checked="onlyFailed">{{ t("logs.failedOnly") }}</n-checkbox>
    </div>

    <div v-if="loading" class="empty">{{ t("logs.loading") }}</div>
    <div v-else-if="!filtered.length" class="empty">
      {{ search || onlyFailed ? t("logs.noMatch") : t("logs.empty") }}
    </div>

    <div v-else class="loglist">
      <article v-for="(entry, index) in filtered" :key="`${entry.at}-${index}`" class="logcard">
        <header class="logrow">
          <span class="dot" :class="entry.success ? 'ok' : 'fail'"></span>
          <b>{{ opLabel(entry.feature) }}</b>
          <span class="badge" :class="entry.success ? 'b-green' : 'b-red'">
            {{ entry.success ? t("logs.success") : t("logs.failed") }}
          </span>
          <span class="faint small">{{ repoLabel(entry) }}</span>
          <span class="grow"></span>
          <span class="faint small mono">{{ timeText(entry.at) }}</span>
          <span class="faint small">{{ t("logs.duration", { ms: entry.durationMs }) }}</span>
          <n-button
            v-if="entry.commands.length"
            size="tiny"
            quaternary
            @click="copyCommands(entry)"
          >
            {{ t("logs.copyAll") }}
          </n-button>
        </header>

        <p v-if="entry.error" class="logerror">{{ t("logs.error") }}：{{ errorText(entry) }}</p>

        <div v-if="entry.commands.length" class="commands">
          <div class="cmdlabel">{{ t("logs.commands") }}</div>
          <div
            v-for="(command, cmdIndex) in entry.commands"
            :key="cmdIndex"
            class="cmdrow"
          >
            <span class="cmdstate" :class="command.success ? 'ok' : 'fail'">
              {{ command.success ? "✓" : "✗" }}
            </span>
            <code>{{ command.command }}</code>
            <span class="faint small">{{ command.durationMs }} ms</span>
          </div>
        </div>
        <p v-else class="faint small">{{ t("logs.noCommands") }}</p>
      </article>
    </div>
  </div>
</template>

<style scoped>
.logs {
  max-width: 1120px;
  margin: 0 auto;
  padding: 18px 22px 32px;
}
.loghead,
.logfilters,
.logrow,
.cmdrow {
  display: flex;
  align-items: center;
  gap: 8px;
}
.loghead h2 {
  margin: 0 0 4px;
}
.loghead p {
  margin: 0;
}
.logfilters {
  margin: 14px 0;
}
.loglist {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.logcard {
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: 4px;
  background: var(--bg-panel);
}
.logrow {
  flex-wrap: wrap;
}
.dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  flex: none;
}
.dot.ok,
.cmdstate.ok {
  background: var(--success);
}
.dot.fail,
.cmdstate.fail {
  background: var(--error);
}
.logerror {
  margin: 8px 0 0;
  color: var(--error);
  font-size: 12px;
}
.commands {
  margin-top: 10px;
  display: flex;
  flex-direction: column;
  gap: 5px;
}
.cmdlabel {
  font-size: 11.5px;
  color: var(--text-faint);
}
.cmdrow {
  align-items: flex-start;
}
.cmdstate {
  width: 12px;
  flex: none;
  margin-top: 1px;
  font-size: 12px;
}
.cmdrow code {
  overflow-wrap: anywhere;
  flex: 1;
}
</style>
