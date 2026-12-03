<script setup lang="ts">
import { NButton, NModal } from "naive-ui";
import GitignoreEditor from "@/components/tools/GitignoreEditor.vue";
import { t } from "@/lib/i18n";

const show = defineModel<boolean>("show", { required: true });
</script>

<template>
  <n-modal
    v-model:show="show"
    preset="card"
    :title="t('workspace.ignoreTitle')"
    style="width: min(680px, 92vw)"
  >
    <GitignoreEditor v-if="show" @saved="show = false" />
    <template #footer>
      <div class="ignore-modal-foot">
        <n-button size="small" @click="show = false">{{ t("common.cancel") }}</n-button>
      </div>
    </template>
  </n-modal>
</template>

<style scoped>
.ignore-modal-foot {
  display: flex;
  justify-content: flex-end;
}
</style>
