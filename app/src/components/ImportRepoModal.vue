<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { NButton, NInput, NModal, useMessage } from "naive-ui";
import { pickFolder } from "@/ipc";
import { t } from "@/lib/i18n";
import { useProblemReporter } from "@/lib/problems";
import { repoNameFromUrl } from "@/lib/repoUrl";
import { useRepoStore, useUiStore } from "@/stores/repo";

const props = defineProps<{ show: boolean }>();
const emit = defineEmits<{
  (event: "update:show", value: boolean): void;
  (event: "cloned"): void;
}>();

const store = useRepoStore();
const ui = useUiStore();
const message = useMessage();
const report = useProblemReporter();

const url = ref("");
const parent = ref("");
const folder = ref("");
const busy = ref(false);

const derived = computed(() => repoNameFromUrl(url.value));
const folderName = computed(() => folder.value.trim() || derived.value);
/** 只做展示；真正的拼接与校验由后端完成。 */
const finalPath = computed(() => {
  const dir = parent.value.trim().replace(/[\\/]+$/, "");
  if (!dir || !folderName.value) return "";
  const sep = dir.includes("\\") ? "\\" : "/";
  return `${dir}${sep}${folderName.value}`;
});

// 每次打开都套用默认工作目录，但必须由用户点「确认导入」才动手。
watch(
  () => props.show,
  (show) => {
    if (!show) return;
    url.value = "";
    folder.value = "";
    parent.value = ui.settings.defaultWorkDir;
  },
);

async function choose(): Promise<void> {
  const picked = await pickFolder(t("import.pickTitle"));
  if (picked) parent.value = picked;
}

async function submit(): Promise<void> {
  if (!url.value.trim() || !finalPath.value || busy.value) return;
  busy.value = true;
  try {
    await store.cloneRepo(url.value.trim(), finalPath.value);
    message.success(t("import.done", { name: folderName.value }));
    emit("update:show", false);
    emit("cloned");
  } catch (error) {
    report(error);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <n-modal
    :show="props.show"
    preset="card"
    :title="t('import.title')"
    style="width: min(540px, 92vw)"
    @update:show="(value: boolean) => emit('update:show', value)"
  >
    <div class="col">
      <label class="faint small">{{ t("import.url") }}</label>
      <n-input
        v-model:value="url"
        :placeholder="t('import.urlPlaceholder')"
        autofocus
        @keyup.enter="submit"
      />

      <label class="faint small">{{ t("import.location") }}</label>
      <div class="row">
        <n-input
          v-model:value="parent"
          class="grow"
          :placeholder="t('import.locationPlaceholder')"
        />
        <n-button size="small" @click="choose">{{ t("import.choose") }}</n-button>
      </div>
      <span v-if="!ui.settings.defaultWorkDir" class="faint small">
        {{ t("import.noDefaultDir") }}
      </span>

      <label class="faint small">{{ t("import.folder") }}</label>
      <n-input v-model:value="folder" :placeholder="derived || t('import.folderPlaceholder')" />

      <div class="import-preview">
        <span class="faint small">{{ t("import.finalPath") }}</span>
        <span class="mono">{{ finalPath || "—" }}</span>
      </div>
      <span class="faint small">{{ t("import.confirmHint") }}</span>
    </div>

    <template #footer>
      <div class="row">
        <span class="grow"></span>
        <n-button size="small" @click="emit('update:show', false)">{{ t("common.cancel") }}</n-button>
        <n-button
          size="small"
          type="primary"
          :loading="busy"
          :disabled="!url.trim() || !finalPath"
          @click="submit"
        >
          {{ t("import.confirm") }}
        </n-button>
      </div>
    </template>
  </n-modal>
</template>

<style scoped>
.import-preview {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 3px;
  background: var(--bg-sunken);
  overflow-wrap: anywhere;
}
</style>
