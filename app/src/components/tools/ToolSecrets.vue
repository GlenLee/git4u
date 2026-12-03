<script setup lang="ts">
import { api } from "@/ipc";
import type { SecretFinding } from "@/ipc/types";
import { t } from "@/lib/i18n";
import { useToolData } from "@/lib/tools";

const emit = defineEmits<{ open: [finding: SecretFinding] }>();

const { data, loading } = useToolData((id) => api.secretScan(id, 200));
</script>

<template>
  <div v-if="loading" class="faint small">{{ t("tools.loading") }}</div>
  <template v-else-if="data?.length">
    <table class="tool-table">
      <thead>
        <tr>
          <th>{{ t("tools.file") }}</th>
          <th>{{ t("tools.secretLine") }}</th>
          <th>{{ t("tools.secretPattern") }}</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        <tr
          v-for="item in data"
          :key="`${item.path}:${item.line}:${item.pattern}`"
          class="clickable"
          @click="emit('open', item)"
        >
          <td class="mono ellipsis" :title="item.path">{{ item.path }}</td>
          <td class="mono">{{ item.line }}</td>
          <td class="mono">{{ item.pattern }}</td>
          <td class="right">
            <button class="link" @click.stop="emit('open', item)">
              {{ t("tools.view") }}
            </button>
          </td>
        </tr>
      </tbody>
    </table>
    <div class="note mt12">{{ t("tools.secretsNote") }}</div>
  </template>
  <div v-else class="faint small">{{ t("tools.secretsEmpty") }}</div>
</template>
