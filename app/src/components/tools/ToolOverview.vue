<script setup lang="ts">
import { computed } from "vue";
import { api } from "@/ipc";
import { midStateLabel, t } from "@/lib/i18n";
import { useToolData } from "@/lib/tools";
import { useRepoStore } from "@/stores/repo";

const store = useRepoStore();
const { data: files } = useToolData((id) => api.files(id));
const { data: backups } = useToolData((id) => api.backupRefs(id));

const fileCount = computed(() => files.value?.length ?? 0);
const backupCount = computed(() => backups.value?.length ?? 0);
</script>

<template>
  <dl class="facts">
    <dt>{{ t("tools.branch") }}</dt>
    <dd>{{ store.currentBranch || "—" }}</dd>
    <dt>{{ t("tools.head") }}</dt>
    <dd class="mono">{{ store.status?.head.oid?.slice(0, 7) ?? "—" }}</dd>
    <dt>{{ t("tools.upstream") }}</dt>
    <dd class="mono">{{ store.status?.upstream?.name ?? t("tools.none") }}</dd>
    <dt>{{ t("tools.aheadBehind") }}</dt>
    <dd>↑ {{ store.activeRepo?.ahead ?? 0 }} / ↓ {{ store.activeRepo?.behind ?? 0 }}</dd>
    <dt>{{ t("tools.staged") }}</dt>
    <dd>{{ store.stagedCount }}</dd>
    <dt>{{ t("tools.unstaged") }}</dt>
    <dd>{{ store.unstagedCount }}</dd>
    <dt>{{ t("tools.conflicts") }}</dt>
    <dd>{{ store.conflictCount }}</dd>
    <dt>{{ t("tools.midState") }}</dt>
    <dd>{{ store.status?.midState ? midStateLabel(store.status.midState) : t("tools.none") }}</dd>
    <dt>{{ t("tools.fileCount") }}</dt>
    <dd>{{ fileCount }}</dd>
    <dt>{{ t("tools.backupCount") }}</dt>
    <dd>{{ backupCount }}</dd>
    <dt>{{ t("tools.path") }}</dt>
    <dd class="mono">{{ store.activeRepo?.path ?? "—" }}</dd>
  </dl>
  <div class="note mt12">{{ t("tools.overviewNote") }}</div>
</template>
