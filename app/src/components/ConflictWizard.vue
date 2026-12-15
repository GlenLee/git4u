<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { NButton, NInput, NModal, useMessage } from "naive-ui";
import type {
  ConflictEntry,
  ConflictOverview,
  ConflictSides,
  ConflictKind,
  ResolveMode,
} from "@/ipc/types";
import { closeConflictWizard, wizardOpen } from "@/lib/conflictWizard";
import { api } from "@/ipc";
import { loadAiConfig, mergeConflictWithAi } from "@/lib/ai";
import { t } from "@/lib/i18n";
import { relativeTime } from "@/lib/format";
import { useProblemReporter } from "@/lib/problems";
import { useRepoStore } from "@/stores/repo";

const repo = useRepoStore();
const message = useMessage();
const report = useProblemReporter();

type Step = "s1" | "s2" | "s3" | "s4" | "s5" | "done";
/** `both` 是二次询问的伪选项，`edit` 是手动编辑合并结果。 */
type PickedMode = ResolveMode | "both" | "edit";

const stepChips = ["s1", "s2", "s3", "s4", "s5"] as const;

const step = ref<Step>("s1");
const overview = ref<ConflictOverview | null>(null);
const loading = ref(false);
const busy = ref(false);
const allPaths = ref<string[]>([]);
const skipped = ref<Set<string>>(new Set());
const doneSet = ref<Set<string>>(new Set());
const currentPath = ref<string | null>(null);
const sidesCache = ref<Map<string, ConflictSides>>(new Map());
const selection = ref<PickedMode | null>(null);
const bothAsk = ref(false);
// 手动编辑：内容取自工作区里的冲突文件（含标记），保存时走 mode=content。
const editText = ref("");
const editLoading = ref(false);
const editError = ref("");
let editLoadedPath: string | null = null;
let editSeq = 0;
const check = ref<{
  leftoverMarkers: string[];
  unresolved: string[];
  eolMixed: boolean;
} | null>(null);
const commitMessage = ref("");
const showAll = ref(false);
/** AI 合并结果（可编辑）；selection === "content" 时生效。 */
const aiText = ref<string | null>(null);
const aiBusy = ref(false);
const aiReady = ref(false);

// 弹窗确认（discard 级）与打字确认（批量 / 放弃）。
const discardModal = ref<{ show: boolean; warn: string; action: (() => Promise<void>) | null }>({
  show: false,
  warn: "",
  action: null,
});
const typedModal = ref<{
  show: boolean;
  title: string;
  warn: string;
  input: string;
  action: (() => Promise<void>) | null;
}>({ show: false, title: "", warn: "", input: "", action: null });

const entriesByPath = computed(() => {
  const map = new Map<string, ConflictEntry>();
  for (const entry of overview.value?.entries ?? []) map.set(entry.path, entry);
  return map;
});
const currentEntry = computed(() =>
  currentPath.value ? (entriesByPath.value.get(currentPath.value) ?? null) : null,
);
const currentSides = computed(() =>
  currentPath.value ? (sidesCache.value.get(currentPath.value) ?? null) : null,
);
const total = computed(() => allPaths.value.length);
const doneCount = computed(() => allPaths.value.filter((path) => doneSet.value.has(path)).length);
const pendingPaths = computed(() =>
  allPaths.value.filter((path) => !doneSet.value.has(path)),
);
const theirsName = computed(() => overview.value?.theirsAuthor ?? null);
const backupNote = computed(() =>
  overview.value?.backupRef
    ? t("conflict.backupNote", { backup: overview.value.backupRef })
    : "",
);

function kindLabel(kind: ConflictKind): string {
  return t(`conflict.kind.${kind}`);
}

function sideText(kind: "ours" | "theirs"): string {
  const entry = currentEntry.value;
  if (!entry) return "";
  const side = entry.summary[kind];
  return t("conflict.s3.sideSummary", {
    author: side.author || "—",
    time: relativeTime(side.committedAt),
    add: side.additions,
    del: side.deletions,
  });
}

function keyLines(text: string | null): string {
  if (!text) return "";
  return text
    .split("\n")
    .filter((line) => line.trim())
    .slice(0, 2)
    .join("\n");
}

// ---------------------------------------------------------------------------
// 打开 / 关闭与外部回扫
// ---------------------------------------------------------------------------

let poll: ReturnType<typeof setInterval> | undefined;

watch(wizardOpen, (open) => {
  if (open) {
    void load();
    poll = setInterval(() => void rescan(), 5000);
  } else {
    if (poll) clearInterval(poll);
    poll = undefined;
  }
});

onBeforeUnmount(() => {
  if (poll) clearInterval(poll);
});

async function load(): Promise<void> {
  loading.value = true;
  try {
    const ov = await repo.conflictOverview();
    overview.value = ov;
    skipped.value = new Set(
      ov.entries.filter((entry) => entry.kind === "bothDeleted").map((entry) => entry.path),
    );
    allPaths.value = ov.entries
      .filter((entry) => entry.kind !== "bothDeleted")
      .map((entry) => entry.path);
    doneSet.value = new Set();
    selection.value = null;
    bothAsk.value = false;
    aiText.value = null;
    resetEdit();
    currentPath.value = allPaths.value[0] ?? null;
    commitMessage.value = defaultCommitMessage();
    aiReady.value = !!loadAiConfig();
    // 没有待解决文件但仍在中间态（如 rebase 暂停等确认）：直接进收尾。
    step.value = allPaths.value.length === 0 ? "s5" : "s1";
  } catch (error) {
    report(error);
    closeConflictWizard();
  } finally {
    loading.value = false;
  }
}

/** 外部编辑器改动回扫：已解决的文件自动移出队列。 */
async function rescan(): Promise<void> {
  if (!wizardOpen.value || busy.value) return;
  try {
    const ov = await repo.conflictOverview();
    const remaining = new Set(ov.entries.map((entry) => entry.path));
    const done = new Set(doneSet.value);
    for (const path of allPaths.value) {
      if (!remaining.has(path)) done.add(path);
    }
    doneSet.value = done;
    overview.value = ov;
    if (currentPath.value && done.has(currentPath.value)) advance();
    if (pendingPaths.value.length === 0 && step.value === "s3") step.value = "s4";
  } catch {
    // 全部解决 / 已放弃后 overview 会报「没有冲突」，保持静默。
  }
}

// ---------------------------------------------------------------------------
// S2 总览
// ---------------------------------------------------------------------------

const visibleRows = computed(() => {
  const rows = overview.value?.entries ?? [];
  return showAll.value ? rows : rows.slice(0, 50);
});

function rowStatus(path: string): "pending" | "done" | "skipped" {
  if (doneSet.value.has(path)) return "done";
  if (skipped.value.has(path)) return "skipped";
  return "pending";
}

function openFile(path: string): void {
  currentPath.value = path;
  selection.value = null;
  bothAsk.value = false;
  aiText.value = null;
  resetEdit();
  step.value = "s3";
  void loadSides(path);
}

function resetEdit(): void {
  editSeq += 1;
  editText.value = "";
  editLoading.value = false;
  editError.value = "";
  editLoadedPath = null;
}

async function loadSides(path: string): Promise<void> {
  if (sidesCache.value.has(path)) return;
  try {
    const sides = await repo.conflictSides(path);
    const next = new Map(sidesCache.value);
    next.set(path, sides);
    sidesCache.value = next;
  } catch (error) {
    report(error);
  }
}

/** AI 合并只适用于未截断的文本冲突。 */
const canAiMerge = computed(() => {
  const entry = currentEntry.value;
  const sides = currentSides.value;
  return (
    aiReady.value &&
    !!entry &&
    entry.kind !== "binary" &&
    !!sides &&
    !sides.binary &&
    !sides.truncated
  );
});

async function runAiMerge(): Promise<void> {
  const path = currentPath.value;
  if (!path || aiBusy.value) return;
  await loadSides(path);
  const sides = sidesCache.value.get(path);
  if (!sides) return;
  aiBusy.value = true;
  try {
    aiText.value = await mergeConflictWithAi(path, sides);
    selection.value = "content";
    bothAsk.value = false;
  } catch (error) {
    report(error);
  } finally {
    aiBusy.value = false;
  }
}

/** 手动编辑的起点是工作区里的冲突文件；读不到（一侧删除）时用现有内容起稿。 */
async function loadEditContent(): Promise<void> {
  const path = currentPath.value;
  if (!path || editLoadedPath === path) return;
  const seq = ++editSeq;
  editLoading.value = true;
  editError.value = "";
  try {
    const preview = await api.filePreview(repo.activeId ?? "", path);
    if (seq !== editSeq) return;
    if (preview.binary || preview.truncated) {
      editError.value = t("conflict.s3.binaryHint");
      return;
    }
    editText.value = preview.content;
    editLoadedPath = path;
  } catch {
    if (seq !== editSeq) return;
    const sides = currentSides.value;
    editText.value = sides?.ours ?? sides?.theirs ?? "";
    editLoadedPath = path;
  } finally {
    if (seq === editSeq) editLoading.value = false;
  }
}

// ---------------------------------------------------------------------------
// S3 逐文件解决（傻瓜模式）
// ---------------------------------------------------------------------------

/** 手动编辑只对可完整读取的文本冲突开放，避免保存时截断大文件。 */
const canEdit = computed(() => {
  const sides = currentSides.value;
  return !!sides && !sides.binary && !sides.truncated;
});

const options = computed<Array<{ mode: PickedMode; label: string }>>(() => {
  const entry = currentEntry.value;
  if (!entry) return [];
  const name = theirsName.value;
  const theirsLabel = name
    ? t("conflict.s3.keepTheirs", { name })
    : t("conflict.s3.keepTheirsGeneric");
  let list: Array<{ mode: PickedMode; label: string }>;
  switch (entry.kind) {
    case "bothModified":
    case "bothAdded":
      list = [
        { mode: "ours", label: t("conflict.s3.keepOurs") },
        { mode: "theirs", label: theirsLabel },
        { mode: "both", label: t("conflict.s3.keepBoth") },
      ];
      break;
    case "deletedByUs":
      list = [
        {
          mode: "theirs",
          label: name
            ? t("conflict.s3.keepFileTheirs", { name })
            : t("conflict.s3.keepFileGeneric"),
        },
        { mode: "delete", label: t("conflict.s3.keepDelete") },
      ];
      break;
    case "deletedByThem":
      list = [
        { mode: "ours", label: t("conflict.s3.keepFileOurs") },
        { mode: "delete", label: t("conflict.s3.deleteIt") },
      ];
      break;
    case "binary":
      list = [
        { mode: "ours", label: t("conflict.s3.useOursFile") },
        {
          mode: "theirs",
          label: name
            ? t("conflict.s3.useTheirsFile", { name })
            : t("conflict.s3.useTheirsFileGeneric"),
        },
      ];
      break;
    default:
      list = [
        { mode: "ours", label: t("conflict.s3.keepOurs") },
        { mode: "theirs", label: theirsLabel },
      ];
  }
  if (canEdit.value && entry.kind !== "binary") {
    list.push({ mode: "edit", label: t("common.edit") });
  }
  return list;
});

function pickOption(mode: PickedMode): void {
  if (mode === "both") {
    bothAsk.value = true;
    selection.value = null;
    return;
  }
  bothAsk.value = false;
  selection.value = mode;
  if (mode === "edit") void loadEditContent();
}

function pickBothOrder(order: "oursFirst" | "theirsFirst"): void {
  bothAsk.value = false;
  selection.value = order === "oursFirst" ? "bothOursFirst" : "bothTheirsFirst";
}

const previewText = computed(() => {
  const sides = currentSides.value;
  if (!selection.value) return null;
  if (selection.value === "delete") return null;
  if (selection.value === "edit") return editText.value;
  if (!sides) return "";
  const ours = sides.ours ?? "";
  const theirs = sides.theirs ?? "";
  switch (selection.value) {
    case "ours":
      return ours;
    case "theirs":
      return theirs;
    case "bothOursFirst":
      return joinText(ours, theirs);
    case "bothTheirsFirst":
      return joinText(theirs, ours);
    case "content":
      return aiText.value ?? "";
    default:
      return "";
  }
});

function joinText(first: string, second: string): string {
  if (!first) return second;
  if (!second) return first;
  return first.endsWith("\n") ? first + second : `${first}\n${second}`;
}

const markerFree = computed(() => {
  const text = previewText.value ?? "";
  return !/^(<<<<<<<|>>>>>>>|\|\|\|\|\|\|\|)/m.test(text);
});

/** 手动编辑时把 `=======` 分隔线也算残留，避免只删掉两端标记。 */
const editMarkerFree = computed(
  () => !/^(<<<<<<<|=======|>>>>>>>|\|\|\|\|\|\|\|)/m.test(editText.value),
);
const markersOk = computed(() =>
  selection.value === "edit" ? editMarkerFree.value : markerFree.value,
);

const eolConsistent = computed(() => consistentEol(previewText.value ?? ""));

function consistentEol(text: string): boolean {
  const hasCrlf = text.includes("\r\n");
  const hasLf = /[^\r]\n|^\n/.test(text.replace(/\r\n/g, ""));
  const hasCr = text.replace(/\r\n/g, "").includes("\r");
  return !(hasCrlf && hasLf) && !(hasCrlf && hasCr) && !(hasLf && hasCr);
}

const previewLines = computed(() => {
  const entry = currentEntry.value;
  if (!entry) return { add: 0, del: 0 };
  const ours = entry.summary.ours;
  const theirs = entry.summary.theirs;
  switch (selection.value) {
    case "ours":
      return { add: ours.additions, del: ours.deletions };
    case "theirs":
      return { add: theirs.additions, del: theirs.deletions };
    case "bothOursFirst":
    case "bothTheirsFirst":
      return { add: ours.additions + theirs.additions, del: ours.deletions + theirs.deletions };
    default:
      return { add: 0, del: 0 };
  }
});

const canConfirm = computed(() => {
  if (!selection.value) return false;
  if (selection.value === "edit" && (editLoading.value || !!editError.value)) return false;
  if (selection.value === "delete") return true;
  if (selection.value === "content" && !(aiText.value ?? "").trim()) return false;
  return markersOk.value && eolConsistent.value;
});

function confirmCurrent(): void {
  const mode = selection.value;
  const path = currentPath.value;
  if (!mode || mode === "both" || !path || busy.value) return;
  if (mode === "edit") {
    if (!editMarkerFree.value || editLoading.value || editError.value) return;
    void performResolve(path, "content", editText.value);
    return;
  }
  const run = () =>
    performResolve(path, mode, mode === "content" ? aiText.value ?? "" : undefined);
  if (mode === "theirs") {
    discardModal.value = {
      show: true,
      warn: theirsName.value
        ? t("conflict.s3.discardOursWarn", { name: theirsName.value })
        : t("conflict.s3.discardOursWarnGeneric"),
      action: run,
    };
    return;
  }
  if (mode === "delete") {
    discardModal.value = { show: true, warn: t("conflict.s3.deleteWarn"), action: run };
    return;
  }
  void run();
}

async function performResolve(path: string, mode: ResolveMode, content?: string): Promise<void> {
  busy.value = true;
  try {
    await repo.conflictResolve({ path, mode, content: content ?? null });
    const done = new Set(doneSet.value);
    done.add(path);
    doneSet.value = done;
    selection.value = null;
    bothAsk.value = false;
    message.success(t("conflict.toast.resolved", { path }));
    if (pendingPaths.value.length === 0) {
      step.value = "s4";
      void runCheck();
    } else {
      advance();
    }
  } catch (error) {
    report(error);
  } finally {
    busy.value = false;
  }
}

function advance(): void {
  const next = pendingPaths.value[0] ?? null;
  if (next) {
    openFile(next);
    return;
  }
  selection.value = null;
  bothAsk.value = false;
  step.value = "s4";
  void runCheck();
}

function stepFile(delta: number): void {
  const index = allPaths.value.findIndex((path) => path === currentPath.value);
  if (index < 0) return;
  let nextIndex = index + delta;
  while (
    nextIndex >= 0 &&
    nextIndex < allPaths.value.length &&
    doneSet.value.has(allPaths.value[nextIndex])
  ) {
    nextIndex += delta;
  }
  const next = allPaths.value[nextIndex];
  if (next) openFile(next);
}

function skipCurrent(): void {
  selection.value = null;
  bothAsk.value = false;
  const next = pendingPaths.value.find((path) => path !== currentPath.value);
  if (next) openFile(next);
}

// ---------------------------------------------------------------------------
// S4 安全检查
// ---------------------------------------------------------------------------

async function runCheck(): Promise<void> {
  try {
    check.value = await repo.conflictCheck();
  } catch (error) {
    report(error);
  }
}

const checksPassed = computed(() => {
  const value = check.value;
  if (!value) return false;
  return (
    value.leftoverMarkers.length === 0 && value.unresolved.length === 0 && !value.eolMixed
  );
});

function gotoFile(path: string): void {
  const done = new Set(doneSet.value);
  done.delete(path);
  doneSet.value = done;
  openFile(path);
}

// ---------------------------------------------------------------------------
// S5 收尾
// ---------------------------------------------------------------------------

function defaultCommitMessage(): string {
  const upstream = repo.status?.upstream?.name ?? "";
  const mine = repo.currentBranch || "HEAD";
  const other = upstream.replace(/^origin\//, "");
  return other ? `Merge branch '${other}' into '${mine}'` : `Merge branch into '${mine}'`;
}

async function doFinish(): Promise<void> {
  busy.value = true;
  try {
    await repo.conflictFinish(commitMessage.value);
    message.success(t("conflict.toast.finished"));
    step.value = "done";
  } catch (error) {
    report(error);
  } finally {
    busy.value = false;
  }
}

function goPush(): void {
  closeConflictWizard();
  window.dispatchEvent(new CustomEvent("g4u:push-request"));
}

// ---------------------------------------------------------------------------
// 出口：关闭 / 放弃
// ---------------------------------------------------------------------------

function requestAbort(): void {
  typedModal.value = {
    show: true,
    title: t("conflict.abortTitle"),
    warn: `${t("conflict.abortWarn")} ${backupNote.value}`,
    input: "",
    action: async () => {
      await repo.conflictAbort();
      message.success(t("conflict.toast.aborted"));
      closeConflictWizard();
    },
  };
}

function requestBatch(mode: "ours" | "theirs"): void {
  const paths = pendingPaths.value;
  if (paths.length === 0) return;
  typedModal.value = {
    show: true,
    title: mode === "ours" ? t("conflict.s2.allOurs") : t("conflict.s2.allTheirs"),
    warn: `${
      mode === "ours"
        ? t("conflict.s2.batchOursWarn", { n: paths.length })
        : t("conflict.s2.batchTheirsWarn", { n: paths.length })
    } ${backupNote.value}`,
    input: "",
    action: async () => {
      busy.value = true;
      try {
        for (const path of paths) {
          await repo.conflictResolve({ path, mode });
          const done = new Set(doneSet.value);
          done.add(path);
          doneSet.value = done;
        }
        step.value = "s4";
        void runCheck();
      } catch (error) {
        report(error);
      } finally {
        busy.value = false;
      }
    },
  };
}

async function runTypedConfirm(): Promise<void> {
  const action = typedModal.value.action;
  typedModal.value = { show: false, title: "", warn: "", input: "", action: null };
  if (action) await action();
}

async function runDiscardConfirm(): Promise<void> {
  const action = discardModal.value.action;
  discardModal.value = { show: false, warn: "", action: null };
  if (action) await action();
}

const typedWord = computed(() => t("conflict.typeWord"));
const typedOk = computed(() => typedModal.value.input.trim() === typedWord.value);

// ---------------------------------------------------------------------------
// 键盘
// ---------------------------------------------------------------------------

function onKeydown(event: KeyboardEvent): void {
  if (!wizardOpen.value) return;
  const target = event.target as HTMLElement | null;
  const typing =
    target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA");
  if (event.key === "Escape") {
    if (typedModal.value.show) {
      typedModal.value = { show: false, title: "", warn: "", input: "", action: null };
      return;
    }
    if (discardModal.value.show) {
      discardModal.value = { show: false, warn: "", action: null };
      return;
    }
    if (bothAsk.value) {
      bothAsk.value = false;
      return;
    }
    closeConflictWizard();
    return;
  }
  if (typing) return;
  if (event.ctrlKey && event.key === "Enter" && step.value === "s5") {
    event.preventDefault();
    void doFinish();
    return;
  }
  if (event.key === "Enter") {
    event.preventDefault();
    if (step.value === "s1") step.value = "s2";
    else if (step.value === "s2") {
      const first = pendingPaths.value[0];
      if (first) openFile(first);
    } else if (step.value === "s3") confirmCurrent();
    else if (step.value === "s4" && checksPassed.value) step.value = "s5";
    // 危险动作（s5 完成 / 放弃）不响应 Enter。
    return;
  }
  if (step.value === "s3") {
    if (event.key === "ArrowLeft" || event.key.toLowerCase() === "k") {
      event.preventDefault();
      stepFile(-1);
    } else if (event.key === "ArrowRight" || event.key.toLowerCase() === "j") {
      event.preventDefault();
      stepFile(1);
    } else if (/^[1-9]$/.test(event.key)) {
      const index = Number(event.key) - 1;
      if (bothAsk.value) {
        if (index === 0) pickBothOrder("oursFirst");
        else if (index === 1) pickBothOrder("theirsFirst");
      } else {
        const option = options.value[index];
        if (option) pickOption(option.mode);
      }
    }
  }
}

watch(
  wizardOpen,
  (open) => {
    if (open) window.addEventListener("keydown", onKeydown);
    else window.removeEventListener("keydown", onKeydown);
  },
  { immediate: true },
);
</script>

<template>
  <n-modal
    :show="wizardOpen"
    preset="card"
    :title="t('conflict.wizard.title')"
    style="width: min(980px, 96vw)"
    :mask-closable="false"
    :close-on-esc="false"
    display-directive="if"
    @update:show="(value: boolean) => !value && closeConflictWizard()"
  >
    <!-- 步骤头 -->
    <div class="wz-head">
      <span
        v-for="(item, index) in stepChips"
        :key="item"
        class="wz-step"
        :class="{ active: step === item }"
      >
        {{ index + 1 }}. {{ t(`conflict.step.${item}`) }}
      </span>
      <span class="grow"></span>
      <span class="faint small">{{ t("conflict.exitHint") }}</span>
    </div>

    <!-- S1 诊断 -->
    <div v-if="step === 's1'" class="wz-body">
      <h2 class="wz-title">
        {{ allPaths.length > 0 ? t("conflict.s1.title", { n: allPaths.length }) : t("conflict.s1.reason.generic") }}
      </h2>
      <p class="muted">
        {{ overview?.midState === "merge" ? t("conflict.s1.reason.merge") : t("conflict.s1.reason.generic") }}
      </p>
      <p class="wz-comfort">{{ t("conflict.s1.comfort") }}</p>
      <div class="row mt12">
        <n-button type="primary" @click="step = 's2'">{{ t("conflict.s1.start") }}</n-button>
        <n-button quaternary type="error" @click="requestAbort">{{ t("conflict.s1.abort") }}</n-button>
      </div>
    </div>

    <!-- S2 总览 -->
    <div v-else-if="step === 's2'" class="wz-body">
      <div class="row">
        <div>
          <b>{{ t("conflict.s2.title") }}</b>
          <div class="faint small">{{ t("conflict.s2.subtitle") }}</div>
        </div>
        <span class="grow"></span>
        <span class="badge b-yellow">{{ t("conflict.s2.progress", { done: doneCount, total }) }}</span>
      </div>

      <ul class="wz-list">
        <li v-for="entry in visibleRows" :key="entry.path">
          <button class="wz-row" type="button" @click="openFile(entry.path)">
            <span class="badge plain">{{ kindLabel(entry.kind) }}</span>
            <span class="mono ellipsis">{{ entry.path }}</span>
            <span class="faint small nowrap">
              +{{ entry.summary.ours.additions }} −{{ entry.summary.ours.deletions }} /
              +{{ entry.summary.theirs.additions }} −{{ entry.summary.theirs.deletions }}
            </span>
            <span
              class="badge"
              :class="rowStatus(entry.path) === 'done' ? 'b-green' : rowStatus(entry.path) === 'skipped' ? 'b-purple' : 'b-yellow'"
            >
              {{ t(`conflict.status.${rowStatus(entry.path)}`) }}
            </span>
          </button>
          <div v-if="entry.kind === 'bothDeleted'" class="faint small">
            {{ t("conflict.skipBothDeleted") }}
          </div>
        </li>
      </ul>
      <n-button
        v-if="(overview?.entries.length ?? 0) > 50 && !showAll"
        size="tiny"
        quaternary
        @click="showAll = true"
      >
        {{ t("common.more") }}
      </n-button>

      <div class="row mt12">
        <n-button type="primary" :disabled="pendingPaths.length === 0" @click="openFile(pendingPaths[0] ?? '')">
          {{ t("conflict.s1.start") }}
        </n-button>
        <n-button quaternary :disabled="pendingPaths.length === 0" @click="requestBatch('ours')">
          {{ t("conflict.s2.allOurs") }}
        </n-button>
        <n-button quaternary :disabled="pendingPaths.length === 0" @click="requestBatch('theirs')">
          {{ t("conflict.s2.allTheirs") }}
        </n-button>
        <span class="grow"></span>
        <n-button quaternary type="error" @click="requestAbort">{{ t("conflict.s1.abort") }}</n-button>
      </div>
    </div>

    <!-- S3 逐文件解决 -->
    <div v-else-if="step === 's3'" class="wz-body">
      <div class="row">
        <span class="badge b-blue">
          {{ t("conflict.s3.fileProgress", { index: allPaths.indexOf(currentPath ?? '') + 1, total }) }}
        </span>
        <span class="mono ellipsis">{{ currentPath }}</span>
        <span class="grow"></span>
        <span class="wz-modes">
          <span class="badge b-green">{{ t("conflict.s3.modeFool") }}</span>
          <button
            type="button"
            class="badge wz-mode-btn"
            :class="selection === 'edit' ? 'b-green' : 'plain'"
            :disabled="!canEdit"
            @click="pickOption('edit')"
          >
            {{ t("conflict.s3.modeExpert") }}
          </button>
        </span>
      </div>

      <div v-if="currentEntry?.kind === 'binary'" class="wz-note">
        {{ t("conflict.s3.binaryHint") }}
      </div>

      <div class="wz-cols">
        <!-- 双方摘要 -->
        <div class="wz-side">
          <b>{{ t("conflict.s3.oursTitle") }}</b>
          <div class="faint small">{{ sideText("ours") }}</div>
          <pre class="wz-code">{{ keyLines(currentSides?.ours ?? null) }}</pre>
        </div>
        <div class="wz-side">
          <b>{{ theirsName ? t("conflict.s3.theirsTitle", { name: theirsName }) : t("conflict.s3.theirsGeneric") }}</b>
          <div class="faint small">{{ sideText("theirs") }}</div>
          <pre class="wz-code">{{ keyLines(currentSides?.theirs ?? null) }}</pre>
        </div>
      </div>

      <!-- 三按钮区 / 特殊形态卡片 -->
      <div class="wz-options">
        <template v-if="currentEntry?.kind === 'deletedByUs'">
          <div class="wz-note">{{ t("conflict.s3.udTitleGeneric") }}</div>
        </template>
        <template v-else-if="currentEntry?.kind === 'deletedByThem'">
          <div class="wz-note">{{ t("conflict.s3.duTitleGeneric") }}</div>
        </template>
        <button
          v-for="option in options"
          :key="option.mode"
          type="button"
          class="wz-option"
          :class="{ picked: selection === option.mode }"
          @click="pickOption(option.mode)"
        >
          {{ option.label }}
        </button>
        <div v-if="bothAsk" class="wz-both">
          <span class="muted small">{{ t("conflict.s3.bothOrderAsk") }}</span>
          <n-button size="small" @click="pickBothOrder('oursFirst')">
            {{ t("conflict.s3.oursFirst") }}
          </n-button>
          <n-button size="small" @click="pickBothOrder('theirsFirst')">
            {{ t("conflict.s3.theirsFirst") }}
          </n-button>
        </div>
      </div>

      <div v-if="currentEntry?.kind !== 'binary'" class="row">
        <n-button
          size="small"
          :loading="aiBusy"
          :disabled="!canAiMerge"
          @click="runAiMerge"
        >
          {{ t("conflict.s3.aiMerge") }}
        </n-button>
        <span class="faint small">
          {{ aiReady ? t("conflict.s3.aiHint") : t("conflict.s3.aiOff") }}
        </span>
      </div>

      <!-- 预览条 / 手动编辑 -->
      <div class="wz-preview">
        <div class="row">
          <b class="small">
            {{ selection === "edit" ? t("conflict.s3.modeExpert") : t("conflict.s3.preview") }}
          </b>
          <span class="grow"></span>
          <span
            v-if="selection !== 'content' && selection !== 'edit'"
            class="badge"
            :class="selection ? 'b-green' : 'plain'"
          >
            {{ t("conflict.s3.checkLines", { add: previewLines.add, del: previewLines.del }) }}
          </span>
          <span class="badge" :class="markersOk ? 'b-green' : 'b-red'">
            {{ (markersOk ? "✓ " : "✕ ") + t("conflict.s3.checkMarkers") }}
          </span>
          <span class="badge" :class="eolConsistent ? 'b-green' : 'b-red'">
            {{ (eolConsistent ? "✓ " : "✕ ") + t("conflict.s3.checkEol") }}
          </span>
        </div>
        <n-input
          v-if="selection === 'content'"
          v-model:value="aiText"
          type="textarea"
          :rows="8"
          class="wz-ai-edit"
        />
        <template v-if="selection === 'edit'">
          <div v-if="editLoading" class="faint small">{{ t("common.loading") }}</div>
          <div v-else-if="editError" class="wz-note">{{ editError }}</div>
          <n-input
            v-else
            v-model:value="editText"
            type="textarea"
            class="wz-editor"
            :autosize="{ minRows: 8, maxRows: 20 }"
          />
        </template>
        <pre v-else-if="selection === 'delete'" class="wz-code">{{ t("conflict.s3.previewDeleted") }}</pre>
        <pre v-else-if="previewText !== null" class="wz-code wz-preview-code">{{ previewText || "—" }}</pre>
        <pre v-else class="wz-code faint">{{ t("conflict.s3.previewEmpty") }}</pre>
      </div>

      <div class="row mt12">
        <n-button size="small" @click="stepFile(-1)">{{ t("conflict.s3.prev") }}</n-button>
        <n-button size="small" quaternary @click="skipCurrent">{{ t("conflict.s3.skip") }}</n-button>
        <span class="grow"></span>
        <n-button
          size="small"
          type="primary"
          :disabled="!canConfirm"
          :loading="busy"
          @click="confirmCurrent"
        >
          {{ t("conflict.s3.confirm") }}
        </n-button>
        <n-button size="small" quaternary @click="stepFile(1)">{{ t("conflict.s3.next") }}</n-button>
      </div>
    </div>

    <!-- S4 安全检查 -->
    <div v-else-if="step === 's4'" class="wz-body">
      <b>{{ t("conflict.s4.title") }}</b>
      <p class="faint small">{{ t("conflict.s4.subtitle") }}</p>
      <ul class="wz-checks">
        <li>
          <span class="badge" :class="(check?.leftoverMarkers.length ?? 1) === 0 ? 'b-green' : 'b-red'">
            {{ (check?.leftoverMarkers.length ?? 0) === 0 ? "✓" : "✕" }}
            {{ t("conflict.s4.markers") }}
          </span>
          <n-button
            v-for="path in (check?.leftoverMarkers ?? [])"
            :key="path"
            size="tiny"
            quaternary
            @click="gotoFile(path)"
          >
            {{ path }} · {{ t("conflict.s4.gotoFile") }}
          </n-button>
        </li>
        <li>
          <span class="badge" :class="(check?.unresolved.length ?? 1) === 0 ? 'b-green' : 'b-red'">
            {{ (check?.unresolved.length ?? 0) === 0 ? "✓" : "✕" }}
            {{ t("conflict.s4.resolved") }}
          </span>
          <n-button
            v-for="path in (check?.unresolved ?? [])"
            :key="path"
            size="tiny"
            quaternary
            @click="gotoFile(path)"
          >
            {{ path }} · {{ t("conflict.s4.gotoFile") }}
          </n-button>
        </li>
        <li>
          <span class="badge" :class="check && !check.eolMixed ? 'b-green' : 'b-red'">
            {{ check && !check.eolMixed ? "✓" : "✕" }}
            {{ t("conflict.s4.eol") }}
          </span>
        </li>
      </ul>
      <div class="row mt12">
        <n-button size="small" @click="step = 's3'">{{ t("conflict.s4.back") }}</n-button>
        <span class="grow"></span>
        <n-button size="small" type="primary" :disabled="!checksPassed" @click="step = 's5'">
          {{ t("conflict.s4.finish") }}
        </n-button>
      </div>
    </div>

    <!-- S5 收尾 -->
    <div v-else-if="step === 's5'" class="wz-body">
      <b>{{ t("conflict.s5.title") }}</b>
      <p class="faint small">{{ t("conflict.s5.subtitle") }}</p>
      <label class="small muted">{{ t("conflict.s5.messageLabel") }}</label>
      <n-input
        v-model:value="commitMessage"
        type="textarea"
        :rows="3"
        :placeholder="defaultCommitMessage()"
      />
      <div class="row mt12">
        <n-button type="primary" :loading="busy" @click="doFinish">
          {{ t("conflict.s5.finish") }}
        </n-button>
        <span class="grow"></span>
        <n-button quaternary type="error" @click="requestAbort">{{ t("conflict.s1.abort") }}</n-button>
      </div>
    </div>

    <!-- 完成 -->
    <div v-else class="wz-body">
      <h2 class="wz-title">{{ t("conflict.s5.doneTitle") }}</h2>
      <p class="muted">{{ t("conflict.s5.doneHint") }}</p>
      <div class="row mt12">
        <n-button type="primary" @click="goPush">{{ t("conflict.s5.goPush") }}</n-button>
        <n-button quaternary @click="closeConflictWizard">{{ t("conflict.s5.later") }}</n-button>
      </div>
    </div>

    <template #footer>
      <div class="faint small">
        {{ t("conflict.exitHint") }}
      </div>
    </template>
  </n-modal>

  <!-- discard 级：弹窗确认 -->
  <n-modal
    v-model:show="discardModal.show"
    preset="card"
    :title="t('conflict.s3.discardTitle')"
    style="width: min(480px, 92vw)"
  >
    <p>{{ discardModal.warn }}</p>
    <p class="faint small">{{ backupNote }}</p>
    <template #footer>
      <div class="row">
        <span class="grow"></span>
        <n-button size="small" @click="discardModal.show = false">{{ t("common.cancel") }}</n-button>
        <n-button size="small" type="error" @click="runDiscardConfirm">{{ t("common.ok") }}</n-button>
      </div>
    </template>
  </n-modal>

  <!-- 打字确认（批量 / 放弃） -->
  <n-modal
    v-model:show="typedModal.show"
    preset="card"
    :title="typedModal.title"
    style="width: min(480px, 92vw)"
  >
    <p>{{ typedModal.warn }}</p>
    <p class="faint small">{{ t("conflict.typeToConfirm", { word: typedWord }) }}</p>
    <n-input v-model:value="typedModal.input" :placeholder="typedWord" />
    <template #footer>
      <div class="row">
        <span class="grow"></span>
        <n-button size="small" @click="typedModal.show = false">{{ t("common.cancel") }}</n-button>
        <n-button size="small" type="error" :disabled="!typedOk" @click="runTypedConfirm">
          {{ t("common.ok") }}
        </n-button>
      </div>
    </template>
  </n-modal>
</template>

<style scoped>
.wz-head {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-bottom: 12px;
}
.wz-step {
  font-size: 11.5px;
  color: var(--text-faint);
}
.wz-step.active {
  color: var(--text);
  font-weight: 600;
}
.wz-step.passed {
  color: var(--text-muted);
}
.wz-body {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.wz-title {
  font-size: 18px;
}
.wz-comfort {
  color: var(--primary);
  font-size: 12.5px;
}
.wz-list {
  list-style: none;
  margin: 0;
  padding: 0;
  max-height: 320px;
  overflow: auto;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.wz-row {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 6px 8px;
  border: 1px solid var(--border);
  border-radius: 3px;
  background: none;
  color: inherit;
  font: inherit;
  cursor: pointer;
  text-align: left;
}
.wz-row:hover {
  background: var(--bg-sunken);
}
.wz-cols {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.wz-side {
  border: 1px solid var(--border);
  border-radius: 3px;
  padding: 8px 10px;
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}
.wz-code {
  margin: 0;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 3px;
  background: var(--bg-sunken);
  color: var(--text-muted);
  font-family: var(--mono);
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  max-height: 130px;
  overflow: auto;
}
.wz-preview-code {
  max-height: 180px;
}
.wz-options {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.wz-option {
  padding: 8px 14px;
  border: 1px solid var(--border-strong);
  border-radius: 3px;
  background: none;
  color: inherit;
  font: inherit;
  cursor: pointer;
}
.wz-option:hover {
  border-color: var(--primary);
}
.wz-option.picked {
  border-color: var(--primary);
  color: var(--primary);
  font-weight: 600;
}
.wz-both {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
}
.wz-note {
  color: var(--warning);
  font-size: 12.5px;
}
.wz-preview {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.wz-checks {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.wz-checks li {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.wz-modes {
  display: flex;
  gap: 6px;
}
.wz-mode-btn {
  font: inherit;
  cursor: pointer;
}
.wz-mode-btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.wz-ai-edit :deep(.n-input__textarea-el),
.wz-editor :deep(textarea) {
  font-family: var(--mono);
  font-size: 12px;
  line-height: 1.6;
}
</style>
