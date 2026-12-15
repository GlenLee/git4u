<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  NButton,
  NInput,
  NModal,
  NRadio,
  NRadioGroup,
  useMessage,
} from "naive-ui";
import ImportRepoModal from "@/components/ImportRepoModal.vue";
import { api, pickFolder } from "@/ipc";
import {
  AI_ENDPOINT_PLACEHOLDERS,
  loadAiConfig,
  saveAiConfig,
  testAiConnection,
  type AiConfig,
} from "@/lib/ai";
import { commitTypePrefix } from "@/lib/commitFormat";
import { t, type MessageKey } from "@/lib/i18n";
import { useProblemReporter } from "@/lib/problems";
import { useRepoStore, useUiStore } from "@/stores/repo";

const props = defineProps<{ show: boolean }>();
const emit = defineEmits<{ (event: "update:show", value: boolean): void }>();

const ui = useUiStore();
const repo = useRepoStore();
const message = useMessage();
const report = useProblemReporter();

const steps: Array<{ title: MessageKey; hint: MessageKey }> = [
  { title: "onboarding.step.prefix", hint: "onboarding.step.prefixHint" },
  { title: "onboarding.step.ai", hint: "onboarding.step.aiHint" },
  { title: "onboarding.step.repo", hint: "onboarding.step.repoHint" },
  { title: "onboarding.step.credential", hint: "onboarding.step.credentialHint" },
];
const lastStep = steps.length - 1;
const step = ref(0);
const current = computed(() => steps[step.value]);

const blankAi = (): AiConfig => ({ apiStyle: "openai", endpoint: "", model: "", apiKey: "" });
const ai = ref<AiConfig>(blankAi());
const aiTesting = ref(false);
const importOpen = ref(false);

const cred = ref<{ url: string; mode: "password" | "token"; username: string; password: string }>({
  url: "",
  mode: "password",
  username: "",
  password: "",
});
const credBusy = ref(false);

const aiStyleOptions = computed(() => [
  { label: t("settings.ai.style.openai"), value: "openai" },
  { label: t("settings.ai.style.responses"), value: "responses" },
  { label: t("settings.ai.style.anthropic"), value: "anthropic" },
  { label: t("settings.ai.style.gemini"), value: "gemini" },
  { label: t("settings.ai.style.custom"), value: "custom" },
]);

const endpointPlaceholder = computed(() => AI_ENDPOINT_PLACEHOLDERS[ai.value.apiStyle]);

const prefixSamples = computed(() =>
  ui.settings.commitTypes
    .slice(0, 4)
    .map((type) =>
      `${commitTypePrefix(type, ui.settings.commitPrefixIcons)} ${t("onboarding.prefixSample")}`,
    ),
);

watch(
  () => props.show,
  (show) => {
    if (!show) return;
    step.value = 0;
    ai.value = loadAiConfig() ?? blankAi();
    cred.value = { url: "", mode: "password", username: "", password: "" };
    importOpen.value = false;
  },
);

function close(): void {
  emit("update:show", false);
}

function prev(): void {
  if (step.value > 0) step.value -= 1;
}

function skipStep(): void {
  if (step.value === lastStep) close();
  else step.value += 1;
}

function saveAiDraft(): boolean {
  const config = {
    apiStyle: ai.value.apiStyle,
    endpoint: ai.value.endpoint.trim(),
    model: ai.value.model.trim(),
    apiKey: ai.value.apiKey.trim(),
  };
  if (!config.endpoint && !config.model) return true;
  if (!config.endpoint || !config.model) {
    message.warning(t("settings.ai.required"));
    return false;
  }
  saveAiConfig(config);
  ai.value = loadAiConfig() ?? config;
  message.success(t("settings.ai.saved"));
  return true;
}

async function testAi(): Promise<void> {
  const config = {
    apiStyle: ai.value.apiStyle,
    endpoint: ai.value.endpoint.trim(),
    model: ai.value.model.trim(),
    apiKey: ai.value.apiKey.trim(),
  };
  if (!config.endpoint || !config.model) {
    message.warning(t("settings.ai.required"));
    return;
  }
  aiTesting.value = true;
  try {
    await testAiConnection(config);
    message.success(t("settings.ai.testOk"));
  } catch (error) {
    report(error);
  } finally {
    aiTesting.value = false;
  }
}

async function openRepo(): Promise<void> {
  try {
    const result = await repo.openRepo();
    if (result === "preview") message.info(t("app.previewOnly"), { duration: 5000 });
  } catch (error) {
    report(error);
  }
}

async function saveCredentialDraft(): Promise<boolean> {
  const form = cred.value;
  const filled = form.url.trim() || form.username.trim() || form.password;
  if (!filled) return true;
  if (!form.url.trim() || !form.username.trim() || !form.password) {
    message.warning(t("onboarding.credPartial"));
    return false;
  }
  credBusy.value = true;
  try {
    await api.saveCredential({
      id: null,
      url: form.url.trim(),
      mode: form.mode,
      username: form.username.trim(),
      password: form.password,
    });
    message.success(t("settings.cred.saved"));
    return true;
  } catch (error) {
    report(error);
    return false;
  } finally {
    credBusy.value = false;
  }
}

async function next(): Promise<void> {
  if (credBusy.value) return;
  if (step.value === 1 && !saveAiDraft()) return;
  if (step.value === lastStep) {
    if (!(await saveCredentialDraft())) return;
    close();
    return;
  }
  step.value += 1;
}

async function chooseWorkDir(): Promise<void> {
  const picked = await pickFolder(t("settings.workspace.pickDir"));
  if (picked) ui.settings.defaultWorkDir = picked;
}
</script>

<template>
  <n-modal
    :show="props.show"
    preset="card"
    :title="t('onboarding.title')"
    :mask-closable="false"
    style="width: min(680px, 94vw)"
    @update:show="(value: boolean) => emit('update:show', value)"
  >
    <div class="wizard">
      <p class="faint small">{{ t("onboarding.subtitle") }}</p>
      <div class="wizard-head">
        <span class="badge plain">{{ t("onboarding.progress", { n: step + 1, total: steps.length }) }}</span>
        <b>{{ t(current.title) }}</b>
      </div>
      <p class="faint small">{{ t(current.hint) }}</p>

      <div v-if="step === 0" class="wizard-step">
        <n-radio-group v-model:value="ui.settings.commitPrefixIcons" class="wizard-radios">
          <n-radio :value="true">
            {{ t("onboarding.prefixIcons") }}
            <span class="radio-hint">{{ t("onboarding.prefixIconsHint") }}</span>
          </n-radio>
          <n-radio :value="false">
            {{ t("onboarding.prefixText") }}
            <span class="radio-hint">{{ t("onboarding.prefixTextHint") }}</span>
          </n-radio>
        </n-radio-group>
        <div class="preview">
          <div class="faint small">{{ t("onboarding.preview") }}</div>
          <div v-for="(line, index) in prefixSamples" :key="index">{{ line }}</div>
        </div>
      </div>

      <div v-else-if="step === 1" class="wizard-step">
        <label class="faint small">{{ t("settings.ai.style") }}</label>
        <n-radio-group v-model:value="ai.apiStyle" class="wizard-radios">
          <n-radio v-for="option in aiStyleOptions" :key="option.value" :value="option.value">
            {{ option.label }}
          </n-radio>
        </n-radio-group>

        <label class="faint small">{{ t("settings.ai.endpoint") }}</label>
        <n-input v-model:value="ai.endpoint" :placeholder="endpointPlaceholder" />
        <div class="faint small">{{ t("settings.ai.endpointHint") }}</div>

        <label class="faint small">{{ t("settings.ai.model") }}</label>
        <n-input v-model:value="ai.model" :placeholder="t('settings.ai.modelPlaceholder')" />

        <label class="faint small">{{ t("settings.ai.apiKey") }}</label>
        <n-input
          v-model:value="ai.apiKey"
          type="password"
          show-password-on="click"
          :placeholder="t('settings.ai.apiKeyPlaceholder')"
        />
        <div class="faint small">{{ t("settings.ai.storage") }}</div>
        <div>
          <n-button size="small" :loading="aiTesting" @click="testAi">
            {{ t("onboarding.aiTest") }}
          </n-button>
        </div>
      </div>

      <div v-else-if="step === 2" class="wizard-step">
        <div class="row">
          <n-button size="small" type="primary" @click="openRepo">
            {{ t("onboarding.repoOpen") }}
          </n-button>
          <n-button size="small" @click="importOpen = true">
            {{ t("onboarding.repoImport") }}
          </n-button>
        </div>
        <div v-if="repo.activeRepo" class="note">
          {{ t("onboarding.repoDone", { name: repo.activeRepo.name }) }}
        </div>
        <div class="row">
          <n-input
            v-model:value="ui.settings.defaultWorkDir"
            class="grow"
            size="small"
            :placeholder="t('settings.workspace.defaultDirPlaceholder')"
          />
          <n-button size="small" @click="chooseWorkDir">
            {{ t("settings.workspace.pickDir") }}
          </n-button>
        </div>
        <div class="faint small">{{ t("settings.workspace.defaultDirAffect") }}</div>
      </div>

      <div v-else class="wizard-step">
        <label class="faint small">{{ t("settings.cred.urlLabel") }}</label>
        <n-input v-model:value="cred.url" :placeholder="t('settings.cred.urlPlaceholder')" />

        <label class="faint small">{{ t("settings.cred.method") }}</label>
        <n-radio-group v-model:value="cred.mode" class="wizard-radios">
          <n-radio value="password">{{ t("settings.cred.modePassword") }}</n-radio>
          <n-radio value="token">{{ t("settings.cred.modeToken") }}</n-radio>
        </n-radio-group>

        <label class="faint small">{{ t("settings.cred.username") }}</label>
        <n-input v-model:value="cred.username" placeholder="zhangsan" />

        <label class="faint small">{{ t("settings.cred.password") }}</label>
        <n-input
          v-model:value="cred.password"
          type="password"
          show-password-on="click"
          :placeholder="t('settings.cred.passwordPlaceholderNew')"
        />
        <div class="faint small">{{ t("settings.cred.storage") }}</div>
      </div>
    </div>

    <template #footer>
      <div class="row">
        <n-button size="small" quaternary @click="close">{{ t("onboarding.skipAll") }}</n-button>
        <span class="grow"></span>
        <n-button size="small" :disabled="step === 0" @click="prev">
          {{ t("onboarding.back") }}
        </n-button>
        <n-button size="small" quaternary @click="skipStep">
          {{ t("onboarding.skipStep") }}
        </n-button>
        <n-button size="small" type="primary" :loading="credBusy" @click="next">
          {{ step === lastStep ? t("onboarding.finish") : t("onboarding.next") }}
        </n-button>
      </div>
    </template>
  </n-modal>

  <ImportRepoModal v-model:show="importOpen" @cloned="importOpen = false" />
</template>

<style scoped>
.wizard {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.wizard-head {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 14px;
}
.wizard-step {
  display: flex;
  flex-direction: column;
  gap: 8px;
  max-height: 56vh;
  overflow: auto;
  padding: 2px;
}
.wizard-radios {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.radio-hint {
  margin-left: 8px;
  color: var(--text-faint);
  font-size: 11.5px;
}
</style>
