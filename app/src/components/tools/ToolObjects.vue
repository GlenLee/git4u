<script setup lang="ts">
import { ref } from "vue";
import { NButton } from "naive-ui";
import { api } from "@/ipc";
import { t } from "@/lib/i18n";
import { sizeText, useToolActions, useToolData } from "@/lib/tools";

const { data, loading } = useToolData((id) => api.objectStats(id));
const { store, report, copy } = useToolActions();
const fsckOutput = ref("");
const fsckLoading = ref(false);

async function runFsck(): Promise<void> {
  if (!store.activeId) return;
  fsckLoading.value = true;
  try {
    fsckOutput.value = (await api.fsck(store.activeId)) || t("tools.fsckOk");
  } catch (error) {
    report(error);
  } finally {
    fsckLoading.value = false;
  }
}
</script>

<template>
  <div v-if="loading" class="faint small">{{ t("tools.loading") }}</div>
  <template v-else-if="data">
    <dl class="facts">
      <dt>{{ t("tools.objectsLoose") }}</dt>
      <dd>{{ data.count }} · {{ sizeText(data.sizeKb * 1024) }}</dd>
      <dt>{{ t("tools.objectsPacks") }}</dt>
      <dd>{{ data.packs }} · {{ sizeText(data.sizePackKb * 1024) }}</dd>
      <dt>{{ t("tools.objectsInPack") }}</dt>
      <dd>{{ data.inPack }}</dd>
      <dt>{{ t("tools.objectsGarbage") }}</dt>
      <dd>{{ data.garbage }} · {{ sizeText(data.sizeGarbageKb * 1024) }}</dd>
    </dl>
    <div class="note mt12">{{ t("tools.objectsNote") }}</div>
    <div class="row mt12">
      <n-button size="small" :loading="fsckLoading" @click="runFsck">
        {{ t("tools.fsckRun") }}
      </n-button>
    </div>
    <pre v-if="fsckOutput" class="preview" style="margin-top: 12px">{{ fsckOutput }}</pre>
    <div v-else-if="!fsckLoading" class="faint small" style="margin-top: 8px">
      {{ t("tools.fsckNote") }}
    </div>
    <div class="cmdrow">
      <code>git count-objects -v</code>
      <button class="link" @click="copy('git count-objects -v')">
        {{ t("common.copy") }}
      </button>
    </div>
  </template>
</template>
