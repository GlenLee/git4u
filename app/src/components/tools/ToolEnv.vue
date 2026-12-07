<script setup lang="ts">
import { api } from "@/ipc";
import { t } from "@/lib/i18n";
import { useToolData } from "@/lib/tools";

const { data, loading } = useToolData((id) => api.envReport(id));
</script>

<template>
  <div v-if="loading" class="faint small">{{ t("tools.loading") }}</div>
  <dl v-else-if="data" class="facts">
    <dt>{{ t("tools.envVersion") }}</dt>
    <dd class="mono">{{ data.gitVersion }}</dd>
    <dt>{{ t("tools.envWorkdir") }}</dt>
    <dd class="mono">{{ data.workdir }}</dd>
    <dt>{{ t("tools.envGitDir") }}</dt>
    <dd class="mono">{{ data.gitDir }}</dd>
    <dt>{{ t("tools.envHooks") }}</dt>
    <dd class="mono">{{ data.hooksPath ?? t("tools.none") }}</dd>
    <dt>{{ t("tools.envCredential") }}</dt>
    <dd class="mono">{{ data.credentialHelper ?? t("tools.none") }}</dd>
    <dt>{{ t("tools.envProxy") }}</dt>
    <dd class="mono">{{ data.httpsProxy ?? data.httpProxy ?? t("tools.envDirect") }}</dd>
    <dt>NO_PROXY</dt>
    <dd class="mono">{{ data.noProxy ?? t("tools.none") }}</dd>
  </dl>
</template>
