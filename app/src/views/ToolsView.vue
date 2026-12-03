<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { NButton } from "naive-ui";
import GitignoreEditor from "@/components/tools/GitignoreEditor.vue";
import ToolBackups from "@/components/tools/ToolBackups.vue";
import ToolCleanup from "@/components/tools/ToolCleanup.vue";
import ToolEnv from "@/components/tools/ToolEnv.vue";
import ToolEol from "@/components/tools/ToolEol.vue";
import ToolFilePreview from "@/components/tools/ToolFilePreview.vue";
import ToolIgnore from "@/components/tools/ToolIgnore.vue";
import ToolLarge from "@/components/tools/ToolLarge.vue";
import ToolLocks from "@/components/tools/ToolLocks.vue";
import ToolObjects from "@/components/tools/ToolObjects.vue";
import ToolOverview from "@/components/tools/ToolOverview.vue";
import ToolReflog from "@/components/tools/ToolReflog.vue";
import ToolSecrets from "@/components/tools/ToolSecrets.vue";
import type { SecretFinding } from "@/ipc/types";
import { t } from "@/lib/i18n";
import { useRepoStore } from "@/stores/repo";

const store = useRepoStore();

interface Tool {
  key: string;
  label: string;
  hint: string;
}

const tools = computed<Tool[]>(() => [
  { key: "overview", label: t("tools.overview"), hint: t("tools.overviewHint") },
  { key: "large", label: t("tools.large"), hint: t("tools.largeHint") },
  { key: "backups", label: t("tools.backups"), hint: t("tools.backupsHint") },
  { key: "gitignore", label: t("tools.gitignore"), hint: t("tools.gitignoreHint") },
  { key: "ignore", label: t("tools.ignore"), hint: t("tools.ignoreHint") },
  { key: "eol", label: t("tools.eol"), hint: t("tools.eolHint") },
  { key: "objects", label: t("tools.objects"), hint: t("tools.objectsHint") },
  { key: "reflog", label: t("tools.reflog"), hint: t("tools.reflogHint") },
  { key: "locks", label: t("tools.locks"), hint: t("tools.locksHint") },
  { key: "env", label: t("tools.env"), hint: t("tools.envHint") },
  { key: "secrets", label: t("tools.secrets"), hint: t("tools.secretsHint") },
  { key: "cleanup", label: t("tools.cleanup"), hint: t("tools.cleanupHint") },
]);

const activeTool = ref("overview");
const preview = ref<{ path: string; line: number | null } | null>(null);

const activeToolLabel = computed(
  () => tools.value.find((tool) => tool.key === activeTool.value)?.label ?? "",
);

function openFinding(finding: SecretFinding): void {
  preview.value = { path: finding.path, line: finding.line };
}

watch(
  () => store.activeId,
  () => {
    activeTool.value = "overview";
    preview.value = null;
  },
);
</script>

<template>
  <div v-if="!store.activeId" class="empty">
    <div class="big">🛠</div>
    <p>{{ t("tools.noRepo") }}</p>
  </div>

  <div v-else class="ws">
    <aside class="toolpane">
      <div class="panehead">
        <b>{{ t("tools.tools") }}</b>
        <span class="grow"></span>
        <span class="badge plain">{{ t("tools.safeFirst") }}</span>
      </div>
      <div class="toolbody">
        <button
          v-for="item in tools"
          :key="item.key"
          class="toolitem"
          :class="{ active: !preview && activeTool === item.key }"
          @click="activeTool = item.key; preview = null"
        >
          <span class="toolhead">
            <b>{{ item.label }}</b>
          </span>
          <span class="toolhint">{{ item.hint }}</span>
        </button>
        <p class="faint small" style="margin: 12px 0 0">{{ t("tools.planNote") }}</p>
      </div>
    </aside>

    <section class="diffpane">
      <div class="panehead">
        <b class="ellipsis">{{ preview ? preview.path : activeToolLabel }}</b>
        <span v-if="preview" class="badge plain">{{ t("tools.readonly") }}</span>
        <span class="grow"></span>
        <n-button v-if="preview" size="tiny" quaternary @click="preview = null">
          {{ t("tools.backToScan") }}
        </n-button>
      </div>

      <div :key="store.activeId ?? ''" class="toolbody">
        <ToolFilePreview
          v-if="preview"
          :path="preview.path"
          :line="preview.line"
        />
        <ToolOverview v-else-if="activeTool === 'overview'" />
        <ToolLarge v-else-if="activeTool === 'large'" />
        <ToolBackups v-else-if="activeTool === 'backups'" />
        <GitignoreEditor v-else-if="activeTool === 'gitignore'" />
        <ToolIgnore v-else-if="activeTool === 'ignore'" />
        <ToolEol v-else-if="activeTool === 'eol'" />
        <ToolObjects v-else-if="activeTool === 'objects'" />
        <ToolReflog v-else-if="activeTool === 'reflog'" />
        <ToolLocks v-else-if="activeTool === 'locks'" />
        <ToolEnv v-else-if="activeTool === 'env'" />
        <ToolSecrets v-else-if="activeTool === 'secrets'" @open="openFinding" />
        <ToolCleanup v-else-if="activeTool === 'cleanup'" />
      </div>
    </section>
  </div>
</template>

<style scoped>
.toolpane {
  width: 280px;
  flex: none;
  display: flex;
  flex-direction: column;
  min-height: 0;
  border-right: 1px solid var(--border);
}
.toolbody {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: 14px 18px;
}
.toolitem {
  display: flex;
  flex-direction: column;
  gap: 3px;
  width: 100%;
  padding: 9px 10px;
  margin-bottom: 6px;
  border: 1px solid var(--border);
  border-radius: 4px;
  background: none;
  color: var(--text);
  font-family: inherit;
  font-size: 12.5px;
  text-align: left;
  cursor: pointer;
}
.toolitem:hover {
  background: var(--bg-hover);
}
.toolitem.active {
  border-color: var(--primary);
  background: var(--accent-dim);
}
.toolhead {
  display: flex;
  align-items: center;
  gap: 6px;
}
.toolhint {
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--text-faint);
}
@media (max-width: 1180px) {
  .toolpane {
    width: 240px;
  }
}
</style>
