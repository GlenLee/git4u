<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { NButton, NCheckbox, NInput, NModal, useMessage } from "naive-ui";
import { api } from "@/ipc";
import type { BranchInfo, FilePreview } from "@/ipc/types";
import { buildPathTree, flattenPathTree } from "@/lib/fileTree";
import { highlightCode } from "@/lib/highlight";
import { localeTag, t } from "@/lib/i18n";
import { useProblemReporter } from "@/lib/problems";
import { useRepoStore } from "@/stores/repo";

const store = useRepoStore();
const message = useMessage();
const report = useProblemReporter();

const selectedName = ref<string>(store.currentBranch);
const createOpen = ref(false);
const newName = ref("");
const checkoutAfter = ref(true);
const checkoutTarget = ref<BranchInfo | null>(null);
const checkoutConfirmOpen = ref(false);
const dirtyCount = computed(
  () => store.stagedCount + store.unstagedCount + store.conflictCount,
);

const selectedBranch = computed<BranchInfo | null>(
  () => store.branches.find((b) => b.name === selectedName.value) ?? null,
);
const tab = ref<"detail" | "files">("detail");
const refName = computed(() => {
  if (selectedBranch.value) return selectedBranch.value.fullName;
  if (selectedName.value.startsWith("tag:")) return `refs/tags/${selectedName.value.slice(4)}`;
  return "";
});
const treePaths = ref<string[]>([]);
const treeLoading = ref(false);
const collapsedRefDirs = ref<Set<string>>(new Set());
const selectedPath = ref("");
const preview = ref<FilePreview | null>(null);
const highlighted = ref<string | null>(null);
const previewLoading = ref(false);
// shortcut: 一次性加载并渲染完整文件树；超大仓库再改成按目录懒加载。
const treeRows = computed(() =>
  flattenPathTree(
    buildPathTree(treePaths.value),
    (path) => collapsedRefDirs.value.has(path),
  ),
);
let treeSeq = 0;
let previewSeq = 0;

const localBranches = computed(() => store.branches.filter((b) => !b.isRemote));
const remoteGroups = computed(() => {
  const map = new Map<string, BranchInfo[]>();
  for (const branch of store.branches.filter((b) => b.isRemote)) {
    const key = branch.remote ?? "remote";
    const list = map.get(key) ?? [];
    list.push(branch);
    map.set(key, list);
  }
  return [...map.entries()];
});

watch(
  () => store.branches,
  (list) => {
    if (!selectedName.value || !list.some((b) => b.name === selectedName.value)) {
      selectedName.value = store.currentBranch || list[0]?.name || "";
    }
  },
  { immediate: true },
);

watch([refName, tab], () => {
  if (tab.value === "files") void loadRefTree();
});

async function loadRefTree(): Promise<void> {
  const id = store.activeId;
  const ref = refName.value;
  if (!id || !ref) return;
  const seq = ++treeSeq;
  previewSeq++;
  treeLoading.value = true;
  treePaths.value = [];
  collapsedRefDirs.value = new Set();
  selectedPath.value = "";
  preview.value = null;
  highlighted.value = null;
  previewLoading.value = false;
  try {
    const paths = await api.treeFiles(id, ref);
    if (seq === treeSeq) treePaths.value = paths;
  } catch (error) {
    if (seq === treeSeq) report(error);
  } finally {
    if (seq === treeSeq) treeLoading.value = false;
  }
}

function toggleRefDir(path: string): void {
  const next = new Set(collapsedRefDirs.value);
  if (next.has(path)) next.delete(path);
  else next.add(path);
  collapsedRefDirs.value = next;
}

async function selectRefFile(path: string): Promise<void> {
  const id = store.activeId;
  const ref = refName.value;
  if (!id || !ref) return;
  const seq = ++previewSeq;
  selectedPath.value = path;
  highlighted.value = null;
  previewLoading.value = true;
  try {
    const file = await api.refFilePreview(id, ref, path);
    if (seq !== previewSeq) return;
    preview.value = file;
    previewLoading.value = false;
    const html = file.binary ? null : await highlightCode(path, file.content);
    if (seq === previewSeq) highlighted.value = html;
  } catch (error) {
    if (seq === previewSeq) {
      preview.value = null;
      report(error);
    }
  } finally {
    if (seq === previewSeq) previewLoading.value = false;
  }
}

function sizeText(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

async function checkout(branch: BranchInfo): Promise<void> {
  if (branch.isRemote || branch.isCurrent) return;
  try {
    await store.checkout(branch.name);
    selectedName.value = branch.name;
    message.success(t("branches.checkedOut", { name: branch.name }));
  } catch (error) {
    report(error);
  }
}

/** 脏工作区先解释改动会跟着切换走，Git 拒绝时也不会静默丢代码。 */
function requestCheckout(branch: BranchInfo): void {
  if (branch.isRemote || branch.isCurrent) return;
  if (dirtyCount.value > 0) {
    checkoutTarget.value = branch;
    checkoutConfirmOpen.value = true;
    return;
  }
  void checkout(branch);
}

async function confirmCheckout(): Promise<void> {
  const branch = checkoutTarget.value;
  checkoutConfirmOpen.value = false;
  checkoutTarget.value = null;
  if (branch) await checkout(branch);
}

async function create(): Promise<void> {
  const name = newName.value.trim();
  if (!name) return;
  try {
    await store.createBranch(name, null, checkoutAfter.value);
    selectedName.value = name;
    newName.value = "";
    createOpen.value = false;
    message.success(t("branches.created", { name }));
  } catch (error) {
    report(error);
  }
}

async function copy(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    message.success(t("common.copied"));
  } catch {
    message.warning(t("common.copyFailed"));
  }
}

function updateTime(ts: number): string {
  if (!ts) return "—";
  return new Date(ts * 1000).toLocaleString(localeTag(), { hour12: false });
}
</script>

<template>
  <div class="branches">
    <div class="bleft">
      <div class="bhead">
        <n-button size="small" type="primary" @click="createOpen = true">
          {{ t("branches.new") }}
        </n-button>
        <span class="right faint small">
          {{ t("branches.counts", { local: localBranches.length, remote: store.branches.length - localBranches.length }) }}
        </span>
      </div>

      <div class="tree">
        <div class="tgroup">{{ t("branches.localGroup", { n: localBranches.length }) }}</div>
        <div
          v-for="branch in localBranches"
          :key="branch.fullName"
          class="tnode"
          :class="{ active: selectedName === branch.name, current: branch.isCurrent }"
          @click="selectedName = branch.name"
          @dblclick="requestCheckout(branch)"
        >
          <span class="gicon">
            <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
              <circle cx="3" cy="3" r="1.5" fill="none" stroke="currentColor" />
              <circle cx="3" cy="9" r="1.5" fill="none" stroke="currentColor" />
              <circle cx="9" cy="4" r="1.5" fill="none" stroke="currentColor" />
              <path d="M3 4.5v3M9 5.5c0 2-2.2 2.2-4.3 2.8" fill="none" stroke="currentColor" />
            </svg>
          </span>
          <span class="bname grow ellipsis" :title="branch.name">{{ branch.name }}</span>
          <span v-if="branch.isCurrent" class="badge b-green">HEAD</span>
          <span v-if="branch.ahead" class="badge b-blue">↑ {{ branch.ahead }}</span>
          <span v-if="branch.behind" class="badge b-purple">↓ {{ branch.behind }}</span>
          <span v-if="branch.gone" class="badge b-red">gone</span>
          <button
            v-if="!branch.isCurrent"
            class="row-action"
            :title="t('branches.checkoutTooltip')"
            @click.stop="requestCheckout(branch)"
          >
            {{ t("branches.checkout") }}
          </button>
        </div>

        <template v-for="group in remoteGroups" :key="group[0]">
          <div class="tgroup">{{ t("branches.remoteGroup", { remote: group[0], n: group[1].length }) }}</div>
          <div
            v-for="branch in group[1]"
            :key="branch.fullName"
            class="tnode"
            :class="{ active: selectedName === branch.name }"
            @click="selectedName = branch.name"
          >
            <span class="gicon">
              <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                <circle cx="3" cy="3" r="1.5" fill="none" stroke="currentColor" />
                <circle cx="3" cy="9" r="1.5" fill="none" stroke="currentColor" />
                <circle cx="9" cy="4" r="1.5" fill="none" stroke="currentColor" />
                <path d="M3 4.5v3M9 5.5c0 2-2.2 2.2-4.3 2.8" fill="none" stroke="currentColor" />
              </svg>
            </span>
            <span class="bname grow ellipsis" :title="branch.name">{{ branch.name }}</span>
          </div>
        </template>

        <div class="tgroup">{{ t("branches.tagsGroup", { n: store.tags.length }) }}</div>
        <div
          v-for="tag in store.tags"
          :key="tag.name"
          class="tnode"
          :class="{ active: selectedName === `tag:${tag.name}` }"
          @click="selectedName = `tag:${tag.name}`"
        >
          <span class="gicon">🏷</span>
          <span class="bname grow ellipsis">{{ tag.name }}</span>
          <span class="chash">{{ tag.oid.slice(0, 7) }}</span>
        </div>
      </div>
    </div>

    <div class="bright">
      <div class="panel" :class="{ 'files-panel': tab === 'files' }">
        <div class="panel-head">
          <b style="color: var(--text)">
            {{ selectedName.startsWith("tag:") ? t("branches.tag") : t("branches.detail") }}
          </b>
          <span v-if="selectedBranch" class="badge b-green">{{ selectedBranch.name }}</span>
          <span v-else-if="selectedName.startsWith('tag:')" class="badge b-yellow">
            {{ selectedName.slice(4) }}
          </span>
          <div class="seg" role="group">
            <button :class="{ on: tab === 'detail' }" @click="tab = 'detail'">
              {{ t("branches.tabDetail") }}
            </button>
            <button :class="{ on: tab === 'files' }" @click="tab = 'files'">
              {{ t("branches.tabFiles") }}
            </button>
          </div>
          <span class="grow"></span>
          <n-button
            v-if="selectedBranch && !selectedBranch.isCurrent && !selectedBranch.isRemote"
            size="small"
            type="primary"
            @click="requestCheckout(selectedBranch)"
          >
            {{ t("branches.checkout") }}
          </n-button>
          <n-button
            v-if="selectedBranch"
            size="small"
            quaternary
            @click="copy(selectedBranch.name)"
          >
            {{ t("branches.copyName") }}
          </n-button>
        </div>
        <div class="panel-body" :class="{ 'file-body': tab === 'files' }">
          <div v-if="tab === 'files'" class="refbrowse">
            <div class="reftree">
              <div class="refbar">
                <b>{{ t("branches.tabFiles") }}</b>
                <span class="faint small">
                  {{ t("branches.fileCount", { n: treePaths.length }) }}
                </span>
                <span class="grow"></span>
                <button class="link" :disabled="!refName" @click="loadRefTree">
                  {{ t("common.refresh") }}
                </button>
              </div>
              <div class="reftreelist">
                <div v-if="!refName" class="faint small refhint">{{ t("branches.pick") }}</div>
                <div v-else-if="treeLoading" class="faint small refhint">
                  {{ t("branches.treeLoading") }}
                </div>
                <div v-else-if="!treePaths.length" class="faint small refhint">
                  {{ t("branches.treeEmpty") }}
                </div>
                <template v-else>
                  <div
                    v-for="row in treeRows"
                    :key="row.node.path"
                    class="refnode"
                    :class="{
                      active: row.node.kind === 'file' && selectedPath === row.node.path,
                      dir: row.node.kind === 'dir',
                    }"
                    :style="{ paddingLeft: `${8 + row.depth * 12}px` }"
                    @click="row.node.kind === 'dir' ? toggleRefDir(row.node.path) : selectRefFile(row.node.path)"
                  >
                    <span class="chevron">
                      {{
                        row.node.kind === "dir"
                          ? collapsedRefDirs.has(row.node.path)
                            ? "▸"
                            : "▾"
                          : ""
                      }}
                    </span>
                    <span class="grow ellipsis refname">{{ row.node.name }}</span>
                    <span v-if="row.node.kind === 'dir'" class="faint small">
                      {{ row.node.fileCount }}
                    </span>
                  </div>
                </template>
              </div>
            </div>
            <div class="refpreview">
              <div class="refbar">
                <span v-if="selectedPath" class="mono small ellipsis">{{ selectedPath }}</span>
                <span v-else class="faint small">{{ t("branches.pickFile") }}</span>
                <span class="grow"></span>
                <span v-if="preview" class="faint small">
                  {{ t("branches.size") }} {{ sizeText(preview.size) }}
                </span>
              </div>
              <div class="refpreviewbody">
                <div v-if="previewLoading" class="faint small">
                  {{ t("branches.fileLoading") }}
                </div>
                <div v-else-if="preview?.binary" class="faint small">
                  {{ t("branches.binary") }}
                </div>
                <template v-else-if="preview">
                  <div v-if="preview.truncated" class="faint small mb8">
                    {{ t("branches.truncated") }}
                  </div>
                  <pre
                    v-if="highlighted"
                    class="refpre"
                    v-html="highlighted"
                  ></pre>
                  <pre v-else class="refpre">{{ preview.content }}</pre>
                </template>
                <div v-else class="faint small">{{ t("branches.pickFile") }}</div>
              </div>
            </div>
          </div>
          <template v-else-if="selectedBranch">
            <dl class="branch-facts">
              <dt>{{ t("branches.name") }}</dt>
              <dd class="mono">{{ selectedBranch.name }}</dd>
              <dt>{{ t("branches.type") }}</dt>
              <dd>{{ selectedBranch.isRemote ? t("branches.remoteTracking") : t("branches.local") }}</dd>
              <dt>{{ t("branches.current") }}</dt>
              <dd>{{ selectedBranch.isCurrent ? t("branches.currentYes") : t("branches.currentNo") }}</dd>
              <dt>{{ t("branches.commit") }}</dt>
              <dd class="mono">{{ selectedBranch.oid }}</dd>
              <dt>{{ t("branches.upstream") }}</dt>
              <dd class="mono">{{ selectedBranch.upstream ?? t("branches.notSet") }}</dd>
              <dt>{{ t("branches.tracking") }}</dt>
              <dd>{{ selectedBranch.track ?? "—" }}</dd>
              <dt>{{ t("branches.lastCommit") }}</dt>
              <dd>{{ updateTime(selectedBranch.updatedAt) }}</dd>
            </dl>
            <div class="note mt12">
              {{ t("branches.limits") }}
            </div>
            <div class="cmdbox mt12">
              <span class="text">git branch -vv --all</span>
              <button class="copy" @click="copy('git branch -vv --all')">{{ t("common.copy") }}</button>
            </div>
          </template>
          <template v-else-if="selectedName.startsWith('tag:')">
            <div class="faint small">
              {{ t("branches.tagPoints", { name: selectedName.slice(4) }) }}
              <span class="mono">
                {{ store.tags.find((t) => t.name === selectedName.slice(4))?.oid ?? "—" }}
              </span>
            </div>
            <div class="note mt12">{{ t("branches.tagLater") }}</div>
          </template>
          <div v-else class="faint small">{{ t("branches.pick") }}</div>
        </div>
      </div>
    </div>

    <n-modal
      v-model:show="createOpen"
      preset="card"
      :title="t('branches.createTitle')"
      style="width: min(420px, 92vw)"
    >
      <div class="col">
        <n-input
          v-model:value="newName"
          :placeholder="t('branches.namePlaceholder')"
          autofocus
          @keyup.enter="create"
        />
        <n-checkbox v-model:checked="checkoutAfter">{{ t("branches.checkoutAfter") }}</n-checkbox>
        <span v-if="checkoutAfter && dirtyCount" class="small" style="color: var(--warning)">
          {{ t("branches.createDirtyWarn") }}
        </span>
        <span class="faint small">{{ t("branches.baseHead") }}</span>
      </div>
      <template #footer>
        <div class="row">
          <span class="grow"></span>
          <n-button size="small" @click="createOpen = false">{{ t("common.cancel") }}</n-button>
          <n-button size="small" type="primary" :disabled="!newName.trim()" @click="create">
            {{ t("branches.create") }}
          </n-button>
        </div>
      </template>
    </n-modal>

    <n-modal
      v-model:show="checkoutConfirmOpen"
      preset="card"
      :title="t('branches.checkoutWarnTitle')"
      style="width: min(520px, 92vw)"
    >
      <div class="col">
        <p>{{ t("branches.checkoutWarn", { n: dirtyCount }) }}</p>
        <p class="faint small">{{ t("branches.checkoutWarnSolution") }}</p>
      </div>
      <template #footer>
        <div class="row">
          <span class="grow"></span>
          <n-button size="small" @click="checkoutConfirmOpen = false">{{ t("common.cancel") }}</n-button>
          <n-button size="small" type="primary" @click="confirmCheckout">
            {{ t("branches.checkoutAnyway") }}
          </n-button>
        </div>
      </template>
    </n-modal>
  </div>
</template>

<style scoped>
.files-panel {
  flex: 1;
  min-height: 0;
}
.file-body {
  padding: 0;
  overflow: hidden;
}
.refbrowse {
  display: flex;
  height: 100%;
  min-height: 0;
}
.reftree {
  width: 260px;
  flex: none;
  display: flex;
  flex-direction: column;
  min-height: 0;
  border-right: 1px solid var(--border);
}
.refpreview {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  min-height: 0;
}
.refbar {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 10px;
  border-bottom: 1px solid var(--border);
  font-size: 12px;
  flex: none;
}
.reftreelist,
.refpreviewbody {
  flex: 1;
  min-height: 0;
  overflow: auto;
}
.reftreelist {
  padding: 4px 0;
}
.refpreviewbody {
  padding: 10px;
}
.refhint {
  padding: 6px 10px;
}
.refnode {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 3px 10px;
  font-size: 12.5px;
  cursor: default;
}
.refnode:hover {
  background: var(--bg-hover);
}
.refnode.active {
  background: var(--accent-dim);
}
.refnode .refname {
  font-family: var(--mono);
}
.refnode.dir,
.refnode.dir .refname {
  color: var(--primary);
}
.refnode.dir .refname {
  font-family: var(--ui);
  font-weight: 500;
}
.refnode.dir:hover .refname {
  color: var(--primary-hover);
}
.refnode .chevron {
  width: 10px;
  flex: none;
  color: var(--text-faint);
  font-size: 10px;
}
.refbar .link {
  border: none;
  background: none;
  padding: 0;
  color: var(--primary);
  font: inherit;
  cursor: pointer;
}
.refbar .link:disabled {
  color: var(--text-faint);
  cursor: default;
}
.refpre {
  margin: 0;
  color: var(--text-muted);
  font-family: var(--mono);
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
