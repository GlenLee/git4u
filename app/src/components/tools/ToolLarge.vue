<script setup lang="ts">
import { api } from "@/ipc";
import { t } from "@/lib/i18n";
import { sizeText, useToolData } from "@/lib/tools";

const { data, loading } = useToolData((id) => api.largeFiles(id, 50));
</script>

<template>
  <div v-if="loading" class="faint small">{{ t("tools.loading") }}</div>
  <div v-else-if="!data?.length" class="faint small">{{ t("tools.largeEmpty") }}</div>
  <table v-else class="tool-table">
    <thead>
      <tr>
        <th>{{ t("tools.file") }}</th>
        <th class="right">{{ t("tools.size") }}</th>
      </tr>
    </thead>
    <tbody>
      <tr v-for="file in data" :key="file.path">
        <td class="mono ellipsis" :title="file.path">{{ file.path }}</td>
        <td class="right faint small">{{ sizeText(file.size) }}</td>
      </tr>
    </tbody>
  </table>
</template>
