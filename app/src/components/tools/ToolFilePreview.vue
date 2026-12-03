<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { api } from "@/ipc";
import type { FilePreview } from "@/ipc/types";
import { t } from "@/lib/i18n";
import { useProblemReporter } from "@/lib/problems";
import { sizeText } from "@/lib/tools";
import { useRepoStore } from "@/stores/repo";

const props = defineProps<{ path: string; line: number | null }>();

const store = useRepoStore();
const report = useProblemReporter();
const preview = ref<FilePreview | null>(null);
const loading = ref(false);
const showFull = ref(false);

const focused = computed(() => {
  const current = preview.value;
  const line = props.line;
  if (!current || current.binary || !line) return null;
  const lines = current.content.split("\n");
  if (line > lines.length) return null;
  const start = Math.max(1, line - 20);
  const end = Math.min(lines.length, line + 20);
  return {
    line,
    start,
    end,
    total: lines.length,
    rows: lines.slice(start - 1, end).map((text, index) => ({
      no: start + index,
      text,
      hit: start + index === line,
    })),
  };
});

async function load(): Promise<void> {
  const id = store.activeId;
  if (!id) return;
  loading.value = true;
  try {
    preview.value = await api.filePreview(id, props.path);
  } catch (error) {
    preview.value = null;
    report(error);
  } finally {
    loading.value = false;
  }
}

onMounted(load);
watch(() => props.path, load);
</script>

<template>
  <div v-if="loading" class="faint small">{{ t("tools.loading") }}</div>
  <template v-else-if="preview">
    <div class="faint small" style="margin-bottom: 10px">
      {{ t("tools.size") }} {{ sizeText(preview.size) }}
      <span v-if="preview.truncated"> · {{ t("tools.truncated") }}</span>
      <button class="link" style="margin-left: 10px" @click="load">
        {{ t("tools.reload") }}
      </button>
    </div>
    <div v-if="preview.binary" class="faint small">{{ t("tools.binary") }}</div>
    <template v-else-if="focused && !showFull">
      <div class="focus-head">
        <span class="faint small">
          {{ t("tools.hitAt", { line: focused.line }) }} ·
          {{ t("tools.focusRange", { start: focused.start, end: focused.end, total: focused.total }) }}
        </span>
        <span class="grow"></span>
        <button class="link" @click="showFull = true">{{ t("tools.showFull") }}</button>
      </div>
      <div class="focus">
        <div
          v-for="row in focused.rows"
          :key="row.no"
          class="focus-line"
          :class="{ hit: row.hit }"
        >
          <span class="ln">{{ row.no }}</span>
          <span class="code">{{ row.text || " " }}</span>
        </div>
      </div>
    </template>
    <template v-else>
      <div v-if="focused" class="focus-head">
        <span class="faint small">{{ t("tools.hitAt", { line: focused.line }) }}</span>
        <span class="grow"></span>
        <button class="link" @click="showFull = false">{{ t("tools.showFocus") }}</button>
      </div>
      <pre class="preview">{{ preview.content }}</pre>
    </template>
  </template>
</template>
