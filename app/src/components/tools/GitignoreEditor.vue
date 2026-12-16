<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { NButton, NCheckbox, NPopconfirm, useMessage } from "naive-ui";
import { api } from "@/ipc";
import { GITIGNORE_TEMPLATES, gitignoreBlock } from "@/lib/gitignoreTemplates";
import { t, type MessageKey } from "@/lib/i18n";
import { useProblemReporter } from "@/lib/problems";
import { useRepoStore } from "@/stores/repo";

const emit = defineEmits<{ saved: [] }>();

const store = useRepoStore();
const message = useMessage();
const report = useProblemReporter();

const loading = ref(false);
const exists = ref(false);
const base = ref("");
const append = ref(false);
const selected = ref<string[]>([]);
const selectedLines = ref<Set<number>>(new Set());
const customContent = ref("");
const deleting = ref(false);
const appending = ref(false);

const currentLines = computed(() => {
  const normalized = base.value.replace(/\r\n/g, "\n");
  if (!normalized.trim()) return [];
  const lines = normalized.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  return lines;
});

const newContent = computed(() =>
  GITIGNORE_TEMPLATES.filter((template) => selected.value.includes(template.id))
    .map(gitignoreBlock)
    .join("\n"),
);
const preview = computed(() => {
  const block = newContent.value;
  if (!append.value || !base.value.trim()) return block;
  return `${base.value.replace(/\s*$/, "")}\n\n${block}`;
});
const canSave = computed(() => !loading.value && newContent.value.trim().length > 0);
const actionLabel = computed(() => {
  if (!exists.value) return t("workspace.ignoreCreate");
  return append.value ? t("workspace.ignoreAppendAction") : t("workspace.ignoreOverwrite");
});

function toggleTemplate(id: string, checked: boolean): void {
  selected.value = checked
    ? [...selected.value, id]
    : selected.value.filter((item) => item !== id);
}

async function load(): Promise<void> {
  if (!store.activeId) return;
  loading.value = true;
  selected.value = [];
  selectedLines.value = new Set();
  try {
    const file = await api.gitignore(store.activeId);
    exists.value = file.exists;
    base.value = file.content;
    append.value = file.exists;
  } catch (error) {
    exists.value = false;
    base.value = "";
    append.value = false;
    report(error);
  } finally {
    loading.value = false;
  }
}

function toggleLine(index: number, checked: boolean): void {
  const next = new Set(selectedLines.value);
  if (checked) next.add(index);
  else next.delete(index);
  selectedLines.value = next;
}

async function deleteSelected(): Promise<void> {
  if (!store.activeId || !selectedLines.value.size || deleting.value) return;
  const remaining = currentLines.value.filter((_, index) => !selectedLines.value.has(index));
  deleting.value = true;
  try {
    const next = remaining.length ? `${remaining.join("\n")}\n` : "";
    await api.writeGitignore(store.activeId, next, false);
    message.success(t("workspace.ignoreDeleteDone"));
    await load();
    await store.refreshStatus();
  } catch (error) {
    report(error);
  } finally {
    deleting.value = false;
  }
}

async function appendCustom(): Promise<void> {
  if (!store.activeId || !customContent.value.trim() || appending.value) return;
  appending.value = true;
  try {
    const content = customContent.value.replace(/\r\n/g, "\n").trim();
    await api.writeGitignore(store.activeId, content, true);
    customContent.value = "";
    message.success(t("workspace.gitignoreAppended"));
    await load();
    await store.refreshStatus();
  } catch (error) {
    report(error);
  } finally {
    appending.value = false;
  }
}

async function save(): Promise<void> {
  if (!store.activeId || !canSave.value) return;
  try {
    await api.writeGitignore(store.activeId, newContent.value, append.value);
    message.success(
      exists.value && append.value
        ? t("workspace.gitignoreAppended")
        : t("workspace.gitignoreCreated"),
    );
    await load();
    emit("saved");
    await store.refreshStatus();
  } catch (error) {
    report(error);
  }
}

onMounted(load);
</script>

<template>
  <div class="ignore-body">
    <p class="faint small" style="margin: 0">
      {{ t("workspace.ignoreIntro") }}
    </p>
    <div class="ignore-templates">
      <n-checkbox
        v-for="template in GITIGNORE_TEMPLATES"
        :key="template.id"
        :checked="selected.includes(template.id)"
        @update:checked="(checked) => toggleTemplate(template.id, checked)"
      >
        <b>{{ template.name }}</b>
        <span class="ignore-hint">{{ t(template.hint as MessageKey) }}</span>
      </n-checkbox>
    </div>

    <n-checkbox v-if="exists" v-model:checked="append">
      {{ t("workspace.ignoreAppend") }}
    </n-checkbox>
    <div v-if="exists && !append" class="ignore-warn">
      {{ t("workspace.ignoreOverwriteWarn") }}
    </div>

    <label class="small muted">{{ t("workspace.ignoreContent") }}</label>
    <pre class="ignore-preview">{{ loading ? t("common.loading") : preview || t("workspace.ignoreEmpty") }}</pre>

    <div class="ignore-foot">
      <span class="faint small">{{ t("workspace.ignoreFoot") }}</span>
      <span class="grow"></span>
      <n-popconfirm
        v-if="exists && !append"
        :positive-text="t('workspace.ignoreOverwrite')"
        :negative-text="t('common.cancel')"
        @positive-click="save"
      >
        <template #trigger>
          <n-button size="small" type="primary" :disabled="!canSave" :loading="loading">
            {{ t("workspace.ignoreOverwrite") }}
          </n-button>
        </template>
        {{ t("workspace.ignoreOverwriteConfirm") }}
      </n-popconfirm>
      <n-button
        v-else
        size="small"
        type="primary"
        :disabled="!canSave"
        :loading="loading"
        @click="save"
      >
        {{ actionLabel }}
      </n-button>
    </div>

    <div class="ignore-section">
      <div class="ignore-section-head">
        <b>{{ t("workspace.ignoreCurrent") }}</b>
        <span class="grow"></span>
        <n-button
          size="small"
          type="error"
          secondary
          :disabled="!selectedLines.size"
          :loading="deleting"
          @click="deleteSelected"
        >
          {{ t("workspace.ignoreDeleteSelected") }}
        </n-button>
      </div>
      <div v-if="currentLines.length" class="ignore-lines">
        <div v-for="(line, index) in currentLines" :key="index" class="ignore-line">
          <n-checkbox
            size="small"
            :checked="selectedLines.has(index)"
            @update:checked="(checked) => toggleLine(index, checked)"
          />
          <code :class="{ faint: !line.trim() }">{{ line || " " }}</code>
        </div>
      </div>
      <div v-else class="faint small">{{ t("workspace.ignoreEmptyFile") }}</div>
    </div>

    <div class="ignore-section">
      <label class="small muted">{{ t("workspace.ignoreCustomLabel") }}</label>
      <n-input
        v-model:value="customContent"
        type="textarea"
        :rows="4"
        :placeholder="t('workspace.ignoreCustomPlaceholder')"
      />
      <div class="ignore-foot">
        <span class="faint small">{{ t("workspace.ignoreCustomHint") }}</span>
        <span class="grow"></span>
        <n-button
          size="small"
          type="primary"
          :disabled="!customContent.trim()"
          :loading="appending"
          @click="appendCustom"
        >
          {{ t("workspace.ignoreCustomApply") }}
        </n-button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.ignore-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
  max-width: 760px;
}
.ignore-templates {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
  gap: 8px 14px;
}
.ignore-hint {
  margin-left: 6px;
  font-size: 11.5px;
  color: var(--text-faint);
}
.ignore-warn {
  font-size: 12px;
  color: var(--warning);
}
.ignore-preview {
  margin: 0;
  max-height: 220px;
  overflow: auto;
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 3px;
  background: var(--bg-sunken);
  color: var(--text-muted);
  font-family: var(--mono);
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
}
.ignore-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
}
.ignore-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding-top: 10px;
  border-top: 1px solid var(--border);
}
.ignore-section-head {
  display: flex;
  align-items: center;
  gap: 8px;
}
.ignore-lines {
  max-height: 220px;
  overflow: auto;
  border: 1px solid var(--border);
  border-radius: 3px;
  background: var(--bg-sunken);
  padding: 4px 8px;
}
.ignore-line {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 2px 0;
}
.ignore-line code {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  line-height: 1.6;
}
</style>
