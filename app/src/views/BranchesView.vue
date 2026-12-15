<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { NButton, NCheckbox, NInput, NModal, useMessage } from "naive-ui";
import { api } from "@/ipc";
import type { BranchInfo, CommitDetail, FilePreview, TagInfo } from "@/ipc/types";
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
const selectedTag = computed<TagInfo | null>(() => {
  const name = selectedName.value.startsWith("tag:") ? selectedName.value.slice(4) : "";
  return store.tags.find((tag) => tag.name === name) ?? null;
});
const tab = ref<"detail" | "files">("detail");
const detail = ref<CommitDetail | null>(null);
const detailLoading = ref(false);
let detailSeq = 0;
const detailOid = computed(
  () => selectedBranch.value?.oid ?? selectedTag.value?.targetOid ?? "",
);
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
  [() => store.branches, () => store.tags],
  ([list]) => {
    const isTag = store.tags.some((tag) => `tag:${tag.name}` === selectedName.value);
    if (
      !selectedName.value ||
      (!isTag && !list.some((b) => b.name === selectedName.value))
    ) {
      selectedName.value = store.currentBranch || list[0]?.name || "";
    }
  },
  { immediate: true },
);

watch(detailOid, (oid) => void loadDetail(oid), { immediate: true });

watch([refName, tab], () => {
  if (tab.value === "files") void loadRefTree();
});

async function loadDetail(oid: string): Promise<void> {
  const id = store.activeId;
  if (!id || !oid) {
    detail.value = null;
    return;
  }
  const seq = ++detailSeq;
  detailLoading.value = true;
  try {
    const next = await api.detail(id, oid);
    if (seq === detailSeq) detail.value = next;
  } catch (error) {
    if (seq === detailSeq) {
      detail.value = null;
      report(error);
    }
  } finally {
    if (seq === detailSeq) detailLoading.value = false;
  }
}

const detailAdditions = computed(
  () => detail.value?.files.reduce((sum, file) => sum + file.additions, 0) ?? 0,
);
const detailDeletions = computed(
  () => detail.value?.files.reduce((sum, file) => sum + file.deletions, 0) ?? 0,
);
const detailParents = computed(
  () => detail.value?.commit.parents.map((oid) => oid.slice(0, 7)).join(" ") ?? "",
);
const taggerText = computed(() => {
  const tag = selectedTag.value;
  if (!tag?.taggerName) return "";
  return tag.taggerEmail ? `${tag.taggerName} <${tag.taggerEmail}>` : tag.taggerName;
});
const tagBody = computed(() => (selectedTag.value?.isAnnotated ? selectedTag.value.tagBody : ""));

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

/** 远程分支名带 remote 前缀（origin/main）；本地同名分支去掉前缀。 */
function localNameOf(branch: BranchInfo): string {
  const prefix = branch.remote ? `${branch.remote}/` : "";
  return prefix && branch.name.startsWith(prefix)
    ? branch.name.slice(prefix.length)
    : branch.name;
}

/** 远程分支是否已有同名本地分支（决定按钮文案：切换还是新建跟踪分支）。 */
function hasLocalOf(branch: BranchInfo): boolean {
  const name = localNameOf(branch);
  return store.branches.some((b) => !b.isRemote && b.name === name);
}

async function checkout(branch: BranchInfo): Promise<void> {
  if (branch.isCurrent) return;
  try {
    if (branch.isRemote) {
      // 远程分支不能直接 switch：已存在同名本地分支就切过去，否则新建跟踪分支。
      const name = localNameOf(branch);
      const existing = store.branches.find((b) => !b.isRemote && b.name === name);
      if (existing) {
        if (existing.isCurrent) return;
        await store.checkout(existing.name);
        selectedName.value = existing.name;
        message.success(t("branches.checkedOut", { name: existing.name }));
        return;
      }
      await store.createBranch(name, branch.fullName, true);
      selectedName.value = name;
      message.success(t("branches.checkedOut", { name }));
      return;
    }
    await store.checkout(branch.name);
    selectedName.value = branch.name;
    message.success(t("branches.checkedOut", { name: branch.name }));
  } catch (error) {
    report(error);
  }
}

/** 脏工作区先解释改动会跟着切换走，Git 拒绝时也不会静默丢代码。 */
function requestCheckout(branch: BranchInfo): void {
  if (branch.isCurrent) return;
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

function fileLetter(change: string): string {
  if (change === "added") return "A";
  if (change === "deleted") return "D";
  if (change === "renamed") return "R";
  if (change === "copied") return "C";
  return "M";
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
          <span v-if="branch.gone" class="badge b-red">{{ t("branches.gone") }}</span>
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
            <button
              v-if="!branch.isCurrent"
              class="row-action"
              :title="t('branches.checkoutTooltip')"
              @click.stop="requestCheckout(branch)"
            >
              {{ t("branches.checkout") }}
            </button>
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
          <span class="chash" :title="t('branches.targetCommit')">{{ tag.targetOid.slice(0, 7) }}</span>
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
          <template v-else-if="selectedBranch || selectedTag">
            <dl class="branch-facts">
              <template v-if="selectedBranch">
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
                <dt>{{ t("branches.aheadBehind") }}</dt>
                <dd>
                  ↑ {{ selectedBranch.ahead }} · ↓ {{ selectedBranch.behind }}
                  <span v-if="selectedBranch.gone" class="badge b-red">{{ t("branches.gone") }}</span>
                </dd>
              </template>
              <template v-else-if="selectedTag">
                <dt>{{ t("branches.name") }}</dt>
                <dd class="mono">{{ selectedTag.name }}</dd>
                <dt>{{ t("branches.type") }}</dt>
                <dd>
                  {{ selectedTag.isAnnotated ? t("branches.annotatedTag") : t("branches.lightweightTag") }}
                </dd>
                <dt>{{ t("branches.tagObject") }}</dt>
                <dd class="mono">{{ selectedTag.oid }}</dd>
                <dt>{{ t("branches.targetCommit") }}</dt>
                <dd class="mono">{{ selectedTag.targetOid }}</dd>
                <dt>{{ t("branches.tagger") }}</dt>
                <dd>{{ taggerText || "—" }}</dd>
                <dt>{{ t("branches.tagDate") }}</dt>
                <dd>{{ updateTime(selectedTag.taggerAt) }}</dd>
                <template v-if="selectedTag.isAnnotated">
                  <dt>{{ t("branches.tagMessage") }}</dt>
                  <dd>{{ selectedTag.subject || "—" }}</dd>
                </template>
              </template>
            </dl>
            <div v-if="selectedBranch && !selectedBranch.isCurrent" class="detail-actions">
              <n-button
                size="small"
                type="primary"
                :title="t('branches.checkoutTooltip')"
                @click="requestCheckout(selectedBranch)"
              >
                {{
                  selectedBranch.isRemote
                    ? hasLocalOf(selectedBranch)
                      ? t("branches.switchRemote", { name: localNameOf(selectedBranch) })
                      : t("branches.switchRemoteNew", { name: localNameOf(selectedBranch) })
                    : t("branches.switchTo")
                }}
              </n-button>
            </div>
            <p v-if="tagBody" class="muted small mt8" style="white-space: pre-wrap">
              {{ tagBody }}
            </p>

            <h3 class="mt12">{{ t("branches.commitInfo") }}</h3>
            <div v-if="detailLoading" class="faint small">{{ t("history.loadingDetail") }}</div>
            <template v-else-if="detail">
              <div class="row mb8">
                <span class="grow" style="color: var(--text); font-weight: 600">
                  {{ detail.commit.summary }}
                </span>
                <span
                  class="badge"
                  :class="detail.commit.pushed ? 'plain' : 'b-yellow'"
                  :title="detail.commit.pushed ? t('history.pushedTitle') : t('history.unpushedTitle')"
                >
                  {{ detail.commit.pushed ? t("history.pushed") : t("history.unpushed") }}
                </span>
              </div>
              <p v-if="detail.body" class="muted small mb8" style="white-space: pre-wrap">
                {{ detail.body }}
              </p>
              <dl class="branch-facts">
                <dt>{{ t("history.author") }}</dt>
                <dd>{{ detail.commit.authorName }} &lt;{{ detail.commit.authorEmail }}&gt;</dd>
                <dt>{{ t("branches.commitTime") }}</dt>
                <dd>{{ updateTime(detail.commit.committedAt) }}</dd>
                <dt>{{ t("history.parents", { n: detail.commit.parents.length }) }}</dt>
                <dd class="mono">{{ detailParents || "—" }}</dd>
                <dt>{{ t("history.changes") }}</dt>
                <dd>
                  {{ t("history.files", { n: detail.files.length }) }}
                  <span class="fstat">
                    <span class="add">+{{ detailAdditions }}</span>
                    <span class="del">−{{ detailDeletions }}</span>
                  </span>
                </dd>
              </dl>
              <div class="detail-files mt12">
                <div v-for="file in detail.files" :key="file.path" class="fitem">
                  <span
                    class="ficon"
                    :class="fileLetter(file.change) === 'A' ? 'a' : fileLetter(file.change) === 'D' ? 'd' : 'm'"
                  >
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
            </template>

            <div v-if="selectedBranch" class="note mt12">{{ t("branches.limits") }}</div>
            <div v-if="selectedBranch" class="cmdbox mt12">
              <span class="text">git branch -vv --all</span>
              <button class="copy" @click="copy('git branch -vv --all')">{{ t("common.copy") }}</button>
            </div>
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
