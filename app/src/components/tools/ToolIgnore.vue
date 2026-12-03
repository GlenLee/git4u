<script setup lang="ts">
import { ref } from "vue";
import { NButton, NInput } from "naive-ui";
import { api } from "@/ipc";
import type { IgnoreMatch } from "@/ipc/types";
import { t } from "@/lib/i18n";
import { useToolActions } from "@/lib/tools";

const { store, report } = useToolActions();
const path = ref("");
const match = ref<IgnoreMatch | null>(null);
const checked = ref(false);
const loading = ref(false);

async function check(): Promise<void> {
  if (!store.activeId || !path.value.trim()) return;
  loading.value = true;
  try {
    match.value = await api.checkIgnore(store.activeId, path.value.trim());
    checked.value = true;
  } catch (error) {
    match.value = null;
    checked.value = false;
    report(error);
  } finally {
    loading.value = false;
  }
}
</script>

<template>
  <div class="row" style="margin-bottom: 12px">
    <n-input
      v-model:value="path"
      size="small"
      :placeholder="t('tools.ignorePlaceholder')"
      style="max-width: 380px"
      @keyup.enter="check"
    />
    <n-button size="small" :loading="loading" @click="check">
      {{ t("tools.check") }}
    </n-button>
  </div>
  <template v-if="checked">
    <dl v-if="match" class="facts">
      <dt>{{ t("tools.ignoreSource") }}</dt>
      <dd class="mono">{{ match.source }}:{{ match.line }}</dd>
      <dt>{{ t("tools.ignorePattern") }}</dt>
      <dd class="mono">{{ match.pattern }}</dd>
    </dl>
    <div v-else class="faint small">{{ t("tools.notIgnored") }}</div>
  </template>
  <div v-else class="faint small">{{ t("tools.ignoreHintDetail") }}</div>
</template>
