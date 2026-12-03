<script setup lang="ts">
import { NButton, NPopconfirm } from "naive-ui";
import { api } from "@/ipc";
import { t } from "@/lib/i18n";
import { useToolActions, useToolData } from "@/lib/tools";

const { data, reload } = useToolData((id) => api.backupRefs(id));
const { createRecoveryBranch, cleanupBackups } = useToolActions();
</script>

<template>
  <div class="row" style="margin-bottom: 12px">
    <span class="faint small">{{ t("tools.backupsHint") }}</span>
    <span class="grow"></span>
    <n-popconfirm
      :positive-text="t('tools.cleanupExpired')"
      :negative-text="t('common.cancel')"
      @positive-click="() => cleanupBackups(reload)"
    >
      <template #trigger>
        <n-button size="tiny" :disabled="!data?.length">
          {{ t("tools.cleanupExpired") }}
        </n-button>
      </template>
      {{ t("tools.cleanupConfirm") }}
    </n-popconfirm>
  </div>
  <div v-if="!data?.length" class="faint small">{{ t("tools.backupsEmpty") }}</div>
  <table v-else class="tool-table">
    <thead>
      <tr>
        <th>{{ t("tools.backupRef") }}</th>
        <th>{{ t("tools.commit") }}</th>
        <th></th>
      </tr>
    </thead>
    <tbody>
      <tr v-for="item in data" :key="item.name">
        <td class="mono ellipsis" :title="item.name">{{ item.name }}</td>
        <td class="mono">{{ item.oid.slice(0, 7) }}</td>
        <td class="right">
          <n-button size="tiny" quaternary @click="createRecoveryBranch(item.oid, 'backup')">
            {{ t("tools.createBranch") }}
          </n-button>
        </td>
      </tr>
    </tbody>
  </table>
</template>
