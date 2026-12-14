<script setup lang="ts">
import { computed, defineAsyncComponent } from "vue";
import {
  NConfigProvider,
  NDialogProvider,
  NMessageProvider,
  darkTheme,
  dateEnUS,
  dateZhCN,
  enUS,
  zhCN,
} from "naive-ui";
import { useRoute } from "vue-router";
import AppShell from "@/components/AppShell.vue";
import ConflictWizard from "@/components/ConflictWizard.vue";
import ProblemDrawer from "@/components/ProblemDrawer.vue";
import { language } from "@/lib/i18n";
import { useUiStore } from "@/stores/repo";

const SettingsView = defineAsyncComponent(() => import("@/views/SettingsView.vue"));
const ui = useUiStore();
const route = useRoute();
const standaloneSettings = computed(() => route.path === "/settings-window");
const naiveLocale = computed(() => (language.value === "zh" ? zhCN : enUS));
const naiveDateLocale = computed(() => (language.value === "zh" ? dateZhCN : dateEnUS));
</script>

<template>
  <n-config-provider
    :theme="ui.isDark ? darkTheme : null"
    :theme-overrides="ui.overrides"
    :locale="naiveLocale"
    :date-locale="naiveDateLocale"
    style="height: 100%"
  >
    <n-message-provider>
      <n-dialog-provider>
        <SettingsView v-if="standaloneSettings" />
        <AppShell v-else />
        <ProblemDrawer />
        <ConflictWizard />
      </n-dialog-provider>
    </n-message-provider>
  </n-config-provider>
</template>
