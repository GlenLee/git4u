import { onMounted, ref, shallowRef } from "vue";
import { useMessage } from "naive-ui";
import { api } from "@/ipc";
import { t } from "@/lib/i18n";
import { useProblemReporter } from "@/lib/problems";
import { useRepoStore } from "@/stores/repo";

export function sizeText(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** 工具页统一的数据读取：挂载时拉一次，失败进问题抽屉。 */
export function useToolData<T>(load: (repoId: string) => Promise<T>) {
  const store = useRepoStore();
  const report = useProblemReporter();
  const data = shallowRef<T | null>(null);
  const loading = ref(false);

  async function reload(): Promise<void> {
    const id = store.activeId;
    if (!id) return;
    loading.value = true;
    try {
      data.value = await load(id);
    } catch (error) {
      report(error);
    } finally {
      loading.value = false;
    }
  }

  onMounted(reload);
  return { data, loading, reload };
}

/** 工具页共用的复制与「恢复分支」动作。 */
export function useToolActions() {
  const store = useRepoStore();
  const message = useMessage();
  const report = useProblemReporter();

  async function copy(text: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(text);
      message.success(t("common.copied"));
    } catch {
      message.warning(t("common.copyFailed"));
    }
  }

  async function createRecoveryBranch(oid: string, label: string): Promise<void> {
    if (!store.activeId) return;
    const safe = label.replace(/[^A-Za-z0-9._-]+/g, "-").replace(/^-+/, "").slice(0, 40);
    const name = `recovery/${safe || "restore"}-${oid.slice(0, 7)}`;
    try {
      await store.createBranch(name, oid, false);
      message.success(t("tools.recoveryCreated", { name }));
    } catch (error) {
      report(error);
    }
  }

  async function cleanupBackups(reload: () => Promise<void>): Promise<void> {
    if (!store.activeId) return;
    try {
      const count = await api.cleanupBackups(store.activeId);
      await reload();
      message.success(count ? t("tools.cleanupDone", { n: count }) : t("tools.cleanupNone"));
    } catch (error) {
      report(error);
    }
  }

  return { store, message, report, copy, createRecoveryBranch, cleanupBackups };
}
