<script setup lang="ts">
import { NButton } from "naive-ui";
import { api } from "@/ipc";
import { t } from "@/lib/i18n";
import { useToolActions, useToolData } from "@/lib/tools";

const { data, loading } = useToolData((id) => api.reflog(id, 100));
const { createRecoveryBranch } = useToolActions();
</script>

<template>
  <div v-if="loading" class="faint small">{{ t("tools.loading") }}</div>
  <template v-else-if="data?.length">
    <table class="tool-table">
      <thead>
        <tr>
          <th>{{ t("tools.reflogSelector") }}</th>
          <th>{{ t("tools.reflogSubject") }}</th>
          <th>{{ t("tools.commit") }}</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="item in data" :key="`${item.selector}:${item.oid}`">
          <td class="mono">{{ item.selector }}</td>
          <td class="ellipsis" :title="item.subject">{{ item.subject }}</td>
          <td class="mono">{{ item.oid.slice(0, 7) }}</td>
          <td class="right">
            <n-button size="tiny" quaternary @click="createRecoveryBranch(item.oid, 'reflog')">
              {{ t("tools.createBranch") }}
            </n-button>
          </td>
        </tr>
      </tbody>
    </table>
    <div class="note mt12">{{ t("tools.reflogNote") }}</div>
  </template>
  <div v-else class="faint small">{{ t("tools.reflogEmpty") }}</div>
</template>
