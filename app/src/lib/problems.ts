import { computed, h, ref } from "vue";
import { useMessage } from "naive-ui";
import { useRouter } from "vue-router";
import { openSettingsWindow } from "@/ipc";
import type { G4uError, Suggestion } from "@/ipc/types";
import { openConflictWizard } from "@/lib/conflictWizard";
import { midStateLabel, t, type MessageKey } from "@/lib/i18n";
import { useRepoStore } from "@/stores/repo";

export type ProblemRisk = "safe" | "caution" | "dangerous";

export interface ProblemAction {
  key: string;
  label: string;
  risk: ProblemRisk;
  /** 后端建议的目标，例如凭证 id。 */
  target: string | null;
  /** 动作成功后是否从列表移除；导航类动作保留问题，等用户处理完再刷新。 */
  dismissOnSuccess?: boolean;
  run: () => void | Promise<unknown>;
}

export interface Problem {
  id: number;
  kind: string | null;
  title: string;
  /** 一句白话原因，直接进 toast 与抽屉。 */
  reason: string | null;
  causes: string[];
  cli: string | null;
  actions: ProblemAction[];
  /** 没有前端动作的原始建议，按提示文案展示。 */
  hints: string[];
  at: number;
}

interface ErrorDescription {
  kind: string | null;
  title: string;
  reason: string | null;
  causes: string[];
  cli: string | null;
  suggestions: Suggestion[];
}

const MAX_PROBLEMS = 20;

// shortcut: 原因与建议按错误码在前端翻译；后端改成多语言文案后删掉这几张表。
const KIND_REASONS: Record<string, MessageKey> = {
  notARepo: "problem.reason.notARepo",
  gitNotFound: "problem.reason.gitNotFound",
  noSuchRepo: "problem.reason.noSuchRepo",
  indexLocked: "problem.reason.indexLocked",
  identityMissing: "problem.reason.identityMissing",
  authFailed: "problem.reason.authFailed",
  checkoutConflict: "problem.reason.checkoutConflict",
  midStateBlocking: "problem.reason.midStateBlocking",
  nothingToCommit: "problem.reason.nothingToCommit",
  emptyMessage: "problem.reason.emptyMessage",
  internal: "problem.reason.internal",
};

/** 有些建议没有可点的前端动作，只展示白话提示。 */
export function suggestionHint(suggestion: Suggestion, kind: string | null): string {
  if (suggestion.action === "manual") {
    if (kind === "checkoutConflict") return t("problem.hint.manual.checkoutConflict");
    if (kind === "authFailed") return t("problem.hint.manual.ssh");
    return t("problem.hint.manual");
  }
  if (suggestion.action === "push.audit") return t("problem.hint.pushAudit");
  return suggestion.label;
}

function firstLine(text: string): string {
  const line = text
    .split(/\r?\n/)
    .map((part) => part.trim())
    .find(Boolean) ?? "";
  return line.length > 180 ? `${line.slice(0, 177)}…` : line;
}

function reasonFor(kind: string | null, causes: string[]): string | null {
  const key = kind ? KIND_REASONS[kind] : undefined;
  if (key) return t(key);
  return causes.map(firstLine).find(Boolean) || null;
}

const problems = ref<Problem[]>([]);
const drawerOpen = ref(false);
let nextId = 1;

export { drawerOpen, problems };

export const problemCount = computed(() => problems.value.length);

export function openProblems(): void {
  drawerOpen.value = true;
}

export function closeProblems(): void {
  drawerOpen.value = false;
}

export function dismissProblem(id: number): void {
  problems.value = problems.value.filter((problem) => problem.id !== id);
}

export function clearProblems(): void {
  problems.value = [];
}

/** 把任意错误收敛成可展示、可执行的问题。 */
export function describeError(error: unknown): ErrorDescription {
  if (error && typeof error === "object" && "human" in error) {
    const shaped = error as G4uError;
    const causes = (shaped.causeChain ?? []).filter(Boolean);
    const kind = shaped.kind ?? null;
    return {
      kind,
      title: shaped.human || t("common.operationFailed"),
      reason: reasonFor(kind, causes),
      causes,
      cli: shaped.cliEquivalent ?? null,
      suggestions: shaped.suggestions ?? [],
    };
  }
  const title =
    error instanceof Error
      ? error.message
      : typeof error === "string"
        ? error
        : t("common.operationFailedRetry");
  return { kind: null, title, reason: null, causes: [], cli: null, suggestions: [] };
}

interface ActionContext {
  repo: ReturnType<typeof useRepoStore>;
  router: ReturnType<typeof useRouter>;
}

const actions: Record<
  string,
  (
    context: ActionContext,
    target: string | null,
  ) => {
    label: string;
    /** 导航类动作不把问题标记为已解决。 */
    keepProblem?: boolean;
    run: () => void | Promise<unknown>;
  }
> = {
  "repo.refresh": ({ repo }) => ({
    label: t("problem.action.refresh"),
    run: () => repo.refreshAll(true, true),
  }),
  "repo.pick": ({ repo }) => ({
    label: t("problem.action.pick"),
    run: () => repo.openRepo(),
  }),
  "app.retry": () => ({
    label: t("problem.action.retry"),
    run: () => window.location.reload(),
  }),
  "credentials.update": ({ repo, router }, target) => ({
    label: t("problem.action.updateCredential"),
    keepProblem: true,
    run: async () => {
      if (await openSettingsWindow(repo.activeId, "credentials", target)) return;
      await router.push({
        path: "/settings",
        query: {
          section: "credentials",
          ...(target ? { credential: target } : {}),
          focus: String(Date.now()),
        },
      });
    },
  }),
  "conflict.wizard": () => ({
    label: t("problem.action.openConflictWizard"),
    keepProblem: true,
    run: () => {
      openConflictWizard();
    },
  }),
};

/** 视图里统一用它报错：toast 只留一行，完整内容进问题抽屉。 */
export function useProblemReporter() {
  const message = useMessage();
  const repo = useRepoStore();
  const router = useRouter();

  return function report(error: unknown): Problem {
    const description = describeError(error);
    const resolved: ProblemAction[] = [];
    const hints: string[] = [];
    for (const suggestion of description.suggestions) {
      const target = suggestion.target ?? null;
      const handler = actions[suggestion.action]?.({ repo, router }, target);
      if (handler) {
        resolved.push({
          key: suggestion.action,
          label: handler.label,
          risk: suggestion.risk,
          target,
          dismissOnSuccess: !handler.keepProblem,
          run: handler.run,
        });
      } else {
        hints.push(suggestionHint(suggestion, description.kind));
      }
    }

    const problem: Problem = {
      id: nextId++,
      kind: description.kind,
      title: description.title,
      reason: description.reason,
      causes: description.causes,
      cli: description.cli,
      actions: resolved,
      hints,
      at: Date.now(),
    };
    problems.value = [problem, ...problems.value].slice(0, MAX_PROBLEMS);

    message.error(
      () =>
        h("div", [
          h("span", [
            problem.title,
            h("button", { class: "problem-toast-action", onClick: openProblems }, t("problem.open")),
          ]),
          problem.reason ? h("div", { class: "problem-toast-reason" }, problem.reason) : null,
        ]),
      { duration: 8000, closable: true },
    );
    return problem;
  };
}

export interface MidStateGuide {
  label: string;
  continueCmd: string | null;
  abortCmd: string | null;
  statusCmd: string;
}

// midState 是结构化 code（merge / rebase / cherryPick / revert / bisect）。
export function midStateGuide(state: string): MidStateGuide {
  const label = midStateLabel(state);
  const guides: Record<string, Omit<MidStateGuide, "label">> = {
    merge: {
      continueCmd: "git commit --no-edit",
      abortCmd: "git merge --abort",
      statusCmd: "git status",
    },
    rebase: {
      continueCmd: "git rebase --continue",
      abortCmd: "git rebase --abort",
      statusCmd: "git status",
    },
    cherryPick: {
      continueCmd: "git cherry-pick --continue",
      abortCmd: "git cherry-pick --abort",
      statusCmd: "git status",
    },
    revert: {
      continueCmd: "git revert --continue",
      abortCmd: "git revert --abort",
      statusCmd: "git status",
    },
    bisect: {
      continueCmd: null,
      abortCmd: "git bisect reset",
      statusCmd: "git bisect log",
    },
  };
  const guide = guides[state.trim()];
  return {
    label,
    ...(guide ?? { continueCmd: null, abortCmd: null, statusCmd: "git status" }),
  };
}
