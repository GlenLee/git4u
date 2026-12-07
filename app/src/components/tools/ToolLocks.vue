<script setup lang="ts">
import { api } from "@/ipc";
import { midStateLabel, t } from "@/lib/i18n";
import { useToolActions, useToolData } from "@/lib/tools";

const { data, loading } = useToolData((id) => api.lockReport(id));
const { copy } = useToolActions();
</script>

<template>
  <div v-if="loading" class="faint small">{{ t("tools.loading") }}</div>
  <template v-else-if="data">
    <dl class="facts">
      <dt>{{ t("tools.lockFile") }}</dt>
      <dd>
        <span v-if="data.indexLock" class="badge b-yellow">
          {{ t("tools.lockPresent", { age: data.indexLock.ageSeconds }) }}
        </span>
        <span v-else class="faint">{{ t("tools.none") }}</span>
      </dd>
      <dt>{{ t("tools.midState") }}</dt>
      <dd>{{ data.midState ? midStateLabel(data.midState) : t("tools.none") }}</dd>
      <dt>{{ t("tools.stateFiles") }}</dt>
      <dd class="mono">{{ data.stateFiles.join(", ") || t("tools.none") }}</dd>
    </dl>
    <div class="note mt12">{{ t("tools.locksNote") }}</div>
    <div class="cmdrow">
      <code>rm .git/index.lock</code>
      <button class="link" @click="copy('rm .git/index.lock')">
        {{ t("common.copy") }}
      </button>
    </div>
    <div class="cmdrow">
      <code>git status</code>
      <button class="link" @click="copy('git status')">{{ t("common.copy") }}</button>
    </div>
  </template>
</template>
