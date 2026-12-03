<script setup lang="ts">
import { api } from "@/ipc";
import { t } from "@/lib/i18n";
import { useToolData } from "@/lib/tools";

const { data, loading } = useToolData((id) => api.eolReport(id));
</script>

<template>
  <div v-if="loading" class="faint small">{{ t("tools.loading") }}</div>
  <template v-else-if="data">
    <dl class="facts">
      <dt>{{ t("tools.eolTotal") }}</dt>
      <dd>{{ data.total }}</dd>
      <dt>LF / CRLF</dt>
      <dd>{{ data.lf }} / {{ data.crlf }}</dd>
      <dt>{{ t("tools.eolMixed") }}</dt>
      <dd>{{ data.mixed }}</dd>
    </dl>
    <table v-if="data.files.length" class="tool-table" style="margin-top: 12px">
      <thead>
        <tr>
          <th>{{ t("tools.file") }}</th>
          <th>i/</th>
          <th>w/</th>
          <th>attr/</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="file in data.files" :key="file.path">
          <td class="mono ellipsis" :title="file.path">{{ file.path }}</td>
          <td class="mono">{{ file.index || "—" }}</td>
          <td class="mono">{{ file.worktree || "—" }}</td>
          <td class="mono">{{ file.attr || "—" }}</td>
        </tr>
      </tbody>
    </table>
    <div v-else class="faint small">{{ t("tools.eolEmpty") }}</div>
    <div class="note mt12">{{ t("tools.eolNote") }}</div>
  </template>
</template>
