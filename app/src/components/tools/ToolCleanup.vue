<script setup lang="ts">
import { NButton, NPopconfirm } from "naive-ui";
import { api } from "@/ipc";
import { t } from "@/lib/i18n";
import { useToolActions, useToolData } from "@/lib/tools";

const { data, reload } = useToolData((id) => api.backupRefs(id));
const { copy, cleanupBackups } = useToolActions();
</script>

<template>
  <dl class="facts">
    <dt>{{ t("tools.backupCount") }}</dt>
    <dd>{{ data?.length ?? 0 }}</dd>
  </dl>
  <div class="row mt12">
    <n-popconfirm
      :positive-text="t('tools.cleanupExpired')"
      :negative-text="t('common.cancel')"
      @positive-click="() => cleanupBackups(reload)"
    >
      <template #trigger>
        <n-button size="small" :disabled="!data?.length">
          {{ t("tools.cleanupExpired") }}
        </n-button>
      </template>
      {{ t("tools.cleanupConfirm") }}
    </n-popconfirm>
  </div>
  <div class="note mt12">{{ t("tools.cleanupNote") }}</div>
  <div class="cmdrow">
    <code>git count-objects -v</code>
    <button class="link" @click="copy('git count-objects -v')">
      {{ t("common.copy") }}
    </button>
  </div>
  <div class="cmdrow">
    <code>git clean -nd</code>
    <button class="link" @click="copy('git clean -nd')">{{ t("common.copy") }}</button>
  </div>
  <div class="cmdrow">
    <code>git gc</code>
    <button class="link" @click="copy('git gc')">{{ t("common.copy") }}</button>
  </div>
</template>
