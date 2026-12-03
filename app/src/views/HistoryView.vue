<script setup lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import { NButton, NInput, NModal, useMessage } from "naive-ui";
import { api } from "@/ipc";
import type { CommitDetail, CommitSummary, UndoPlan } from "@/ipc/types";
import HistoryIcon from "@/components/HistoryIcon.vue";
import { relativeTime } from "@/lib/format";
import { buildGraph } from "@/lib/graph";
import { localeTag, t } from "@/lib/i18n";
import { useProblemReporter } from "@/lib/problems";
import { useRepoStore } from "@/stores/repo";

const store = useRepoStore();
const message = useMessage();
const report = useProblemReporter();

const query = ref("");
const selectedOid = ref<string | null>(null);
const detail = shallowRef<CommitDetail | null>(null);
const detailLoading = ref(false);

const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return store.log;
  return store.log.filter(
    (commit) =>
      commit.summary.toLowerCase().includes(q) ||
      commit.shortOid.includes(q) ||
      commit.oid.includes(q) ||
      commit.authorName.toLowerCase().includes(q),
  );
});

const graph = computed(() => buildGraph(filtered.value));

const unpushedCount = computed(() => store.log.filter((commit) => !commit.pushed).length);

/** 当前 HEAD 的祖先集合：只有这些提交能 soft reset 撤销。 */
const headAncestors = computed(() => {
  const parents = new Map(store.log.map((commit) => [commit.oid, commit.parents]));
  const seen = new Set<string>();
  const stack = store.status?.head.oid ? [store.status.head.oid] : [];
  while (stack.length) {
    const oid = stack.pop();
    if (!oid || seen.has(oid)) continue;
    seen.add(oid);
    for (const parent of parents.get(oid) ?? []) stack.push(parent);
  }
  return seen;
});

const selectedCommit = computed(
  () => store.log.find((commit) => commit.oid === selectedOid.value) ?? null,
);

const canUndo = computed(() => {
  const commit = selectedCommit.value;
  return (
    !!commit &&
    !commit.pushed &&
    commit.parents.length > 0 &&
    !store.status?.midState &&
    headAncestors.value.has(commit.oid)
  );
});

const undoOpen = ref(false);
const undoTarget = ref<CommitSummary | null>(null);
const undoCount = ref(0);

async function undoCommit(commit: CommitSummary, count: number): Promise<void> {
  await store.undoTo(commit.oid, false);
  undoOpen.value = false;
  message.success(t("history.undoDone", { n: count }));
}

async function requestUndo(): Promise<void> {
  const commit = selectedCommit.value;
  if (!commit) return;
  try {
    const plan: UndoPlan = await store.undoTo(commit.oid, true);
    if (plan.commits <= 1) {
      await undoCommit(commit, plan.commits);
      return;
    }
    undoTarget.value = commit;
    undoCount.value = plan.commits;
    undoOpen.value = true;
  } catch (error) {
    report(error);
  }
}

async function confirmUndo(): Promise<void> {
  if (!undoTarget.value) return;
  try {
    await undoCommit(undoTarget.value, undoCount.value);
  } catch (error) {
    report(error);
  }
}

watch(
  filtered,
  (list) => {
    if (!selectedOid.value || !list.some((commit) => commit.oid === selectedOid.value)) {
      selectedOid.value = list[0]?.oid ?? null;
      if (selectedOid.value) void loadDetail();
      else detail.value = null;
    }
  },
  { immediate: true },
);

async function loadDetail(): Promise<void> {
  if (!selectedOid.value || !store.activeId) return;
  detailLoading.value = true;
  try {
    detail.value = await api.detail(store.activeId, selectedOid.value);
  } catch (error) {
    detail.value = null;
    report(error);
  } finally {
    detailLoading.value = false;
  }
}

function select(commit: CommitSummary): void {
  if (selectedOid.value === commit.oid) return;
  selectedOid.value = commit.oid;
  void loadDetail();
}

const AVATAR_COLORS = ["#7c5cd6", "#3d8f5f", "#b0623d", "#4a6fd6", "#8f5c7d", "#3d7c8f"];

function avatarColor(name: string): string {
  let hash = 0;
  for (let i = 0; i < name.length; i++) hash = (hash * 31 + name.charCodeAt(i)) >>> 0;
  return AVATAR_COLORS[hash % AVATAR_COLORS.length];
}

function absoluteTime(ts: number): string {
  return new Date(ts * 1000).toLocaleString(localeTag(), { hour12: false });
}

function isTag(ref: string): boolean {
  return ref.startsWith("tag: ");
}

function refText(ref: string): string {
  if (ref.startsWith("HEAD -> ")) return `HEAD → ${ref.slice(8)}`;
  if (ref.startsWith("tag: ")) return `🏷 ${ref.slice(5)}`;
  return ref;
}

function refClass(ref: string): string {
  if (ref.startsWith("HEAD -> ")) return "b-blue";
  if (ref.includes("/")) return "b-purple";
  return "b-green";
}

function refHint(ref: string): string {
  if (ref.startsWith("HEAD -> ")) return t("history.legendHead");
  if (ref.startsWith("tag: ")) return t("history.legendTag");
  if (ref.includes("/")) return t("history.legendRemote");
  return t("history.legendLocal");
}

/** origin/HEAD 只是远端默认分支的符号别名，和 origin/main 重复，隐藏避免噪音。 */
function visibleRefs(refs: string[]): string[] {
  return refs.filter((ref) => !ref.endsWith("/HEAD"));
}

function fileLetter(change: string): string {
  if (change === "added") return "A";
  if (change === "deleted") return "D";
  if (change === "renamed") return "R";
  if (change === "copied") return "C";
  return "M";
}

async function copy(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    message.success(t("common.copied"));
  } catch {
    message.warning(t("common.copyFailed"));
  }
}
</script>

<template>
  <div class="history">
    <div class="filters">
      <span class="badge plain">{{ store.currentBranch }}</span>
      <div style="width: 260px">
        <n-input v-model:value="query" size="small" clearable :placeholder="t('history.search')" />
      </div>
      <span class="faint small">{{ t("history.count", { shown: filtered.length, total: store.log.length }) }}</span>
      <span v-if="unpushedCount" class="badge b-yellow" :title="t('history.unpushedTitle')">
        {{ t("history.unpushedCount", { n: unpushedCount }) }}
      </span>
      <span class="grow"></span>
      <n-button size="small" quaternary @click="store.refreshAll(true, true)">⟳ {{ t("common.refresh") }}</n-button>
    </div>

    <div class="logwrap">
      <div class="loglist">
        <div v-if="!filtered.length" class="empty">
          <div class="big">◌</div>
          <p>{{ store.log.length ? t("history.emptyFiltered") : t("history.empty") }}</p>
        </div>
        <div
          v-for="(commit, index) in filtered"
          :key="commit.oid"
          class="commit-row"
          :class="{ selected: commit.oid === selectedOid }"
          @click="select(commit)"
        >
          <svg
            class="graph"
            :width="graph.width"
            :height="graph.height"
            aria-hidden="true"
          >
            <line
              v-for="(line, lineIndex) in graph.rows[index].lines"
              :key="lineIndex"
              :x1="line.x1"
              :y1="line.y1"
              :x2="line.x2"
              :y2="line.y2"
              :stroke="line.color"
              stroke-width="2"
            />
            <circle
              :cx="graph.rows[index].lane * 18 + 13"
              cy="14"
              r="4.5"
              :fill="graph.rows[index].color"
            />
          </svg>
          <span class="chash" :title="commit.oid">{{ commit.shortOid }}</span>
          <span class="grow ellipsis" :title="commit.summary">{{ commit.summary }}</span>
          <HistoryIcon
            v-if="commit.parents.length > 1"
            kind="merge"
            :title="t('history.mergeTitle')"
          />
          <HistoryIcon
            :kind="commit.pushed ? 'pushed' : 'unpushed'"
            :title="commit.pushed ? t('history.pushedTitle') : t('history.unpushedTitle')"
          />
          <template v-for="ref in visibleRefs(commit.refs)" :key="ref">
            <span v-if="isTag(ref)" class="tagchip">{{ refText(ref) }}</span>
            <span v-else class="badge" :class="refClass(ref)" :title="refHint(ref)">{{ refText(ref) }}</span>
          </template>
          <span class="avatar" :style="{ background: avatarColor(commit.authorName) }">
            {{ commit.authorName.slice(0, 1) }}
          </span>
          <span class="time" :title="absoluteTime(commit.committedAt)">
            {{ relativeTime(commit.committedAt) }}
          </span>
        </div>
      </div>

      <aside class="detail">
        <div v-if="detailLoading" class="faint small">{{ t("history.loadingDetail") }}</div>
        <template v-else-if="detail">
          <div class="row mb8">
            <span class="chash">{{ detail.commit.shortOid }}</span>
            <span class="right time">{{ absoluteTime(detail.commit.committedAt) }}</span>
          </div>
          <h3 style="margin-top: 0">{{ detail.commit.summary }}</h3>
          <p v-if="detail.body" class="muted small" style="white-space: pre-wrap">
            {{ detail.body }}
          </p>
          <div class="row mt8 mb8">
            <span v-if="store.currentBranch" class="badge b-green">{{ store.currentBranch }}</span>
            <span
              class="badge"
              :class="detail.commit.pushed ? 'plain' : 'b-yellow'"
              :title="detail.commit.pushed ? t('history.pushedTitle') : t('history.unpushedTitle')"
            >
              {{ detail.commit.pushed ? t("history.pushed") : t("history.unpushed") }}
            </span>
            <span class="badge plain">{{ t("history.parents", { n: detail.commit.parents.length }) }}</span>
          </div>
          <dl class="kv">
            <dt>{{ t("history.author") }}</dt>
            <dd>{{ detail.commit.authorName }} &lt;{{ detail.commit.authorEmail }}&gt;</dd>
            <dt>{{ t("history.commit") }}</dt>
            <dd class="mono" style="font-size: 11.5px">{{ detail.commit.oid }}</dd>
            <dt>{{ t("history.changes") }}</dt>
            <dd>
              {{ t("history.files", { n: detail.files.length }) }}
              <span class="fstat">
                <span class="add">+{{ detail.files.reduce((s, f) => s + f.additions, 0) }}</span>
                <span class="del">−{{ detail.files.reduce((s, f) => s + f.deletions, 0) }}</span>
              </span>
            </dd>
          </dl>
          <h3>{{ t("history.changedFiles") }}</h3>
          <div class="detail-files">
            <div v-for="file in detail.files" :key="file.path" class="fitem">
              <span class="ficon" :class="fileLetter(file.change) === 'A' ? 'a' : fileLetter(file.change) === 'D' ? 'd' : 'm'">
                {{ fileLetter(file.change) }}
              </span>
              <span class="fname grow ellipsis" :title="file.path">{{ file.path }}</span>
              <span class="fstat">
                <span v-if="file.additions" class="add">+{{ file.additions }}</span>
                <span v-if="file.deletions" class="del">−{{ file.deletions }}</span>
              </span>
            </div>
            <div v-if="!detail.files.length" class="faint small" style="padding: 8px 10px">
              {{ t("history.noFiles") }}
            </div>
          </div>
          <div class="detail-actions">
            <n-button v-if="canUndo" size="small" type="warning" secondary @click="requestUndo">
              {{ t("history.undoCommit") }}
            </n-button>
            <n-button size="small" @click="copy(detail.commit.oid)">{{ t("history.copyHash") }}</n-button>
            <n-button size="small" quaternary @click="copy(`git show ${detail.commit.shortOid}`)">
              {{ t("history.copyCommand") }}
            </n-button>
          </div>
          <div class="cmdbox mt12">
            <span class="text">git show {{ detail.commit.shortOid }}</span>
            <button class="copy" @click="copy(`git show ${detail.commit.shortOid}`)">{{ t("common.copy") }}</button>
          </div>
        </template>
        <div v-else class="faint small">{{ t("history.pickCommit") }}</div>
      </aside>
    </div>

    <div class="history-legend">
      <span class="legend-title">{{ t("history.legend") }}</span>
      <span class="legend-item">
        <span class="badge b-blue">HEAD → main</span>{{ t("history.legendHead") }}
      </span>
      <span class="legend-item">
        <span class="badge b-green">main</span>{{ t("history.legendLocal") }}
      </span>
      <span class="legend-item">
        <span class="badge b-purple">origin/main</span>{{ t("history.legendRemote") }}
      </span>
      <span class="legend-item">
        <span class="tagchip">🏷 v1.0</span>{{ t("history.legendTag") }}
      </span>
      <span class="legend-item">
        <HistoryIcon kind="unpushed" />{{ t("history.legendUnpushed") }}
      </span>
      <span class="legend-item">
        <HistoryIcon kind="pushed" />{{ t("history.legendPushed") }}
      </span>
      <span class="legend-item">
        <HistoryIcon kind="merge" />{{ t("history.legendMerge") }}
      </span>
    </div>

    <n-modal
      v-model:show="undoOpen"
      preset="card"
      :title="t('history.undoTitle')"
      style="width: min(480px, 92vw)"
    >
      <div class="col">
        <p>{{ t("history.undoConfirm", { n: undoCount }) }}</p>
        <p class="faint small">{{ t("history.undoKeepStaged") }}</p>
        <p v-if="undoTarget" class="faint small">
          {{ undoTarget.shortOid }} · {{ undoTarget.summary }}
        </p>
      </div>
      <template #footer>
        <div class="row">
          <span class="grow"></span>
          <n-button size="small" @click="undoOpen = false">{{ t("common.cancel") }}</n-button>
          <n-button size="small" type="warning" @click="confirmUndo">
            {{ t("history.undoConfirmOk") }}
          </n-button>
        </div>
      </template>
    </n-modal>
  </div>
</template>
