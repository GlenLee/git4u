import { api } from "@/ipc";
import type { FileDiff, StatusEntry } from "@/ipc/types";
import { language, t } from "@/lib/i18n";

export interface AiConfig {
  /** OpenAI 兼容的完整接口地址，例如 https://api.openai.com/v1/chat/completions。 */
  endpoint: string;
  model: string;
  /** 本地接口可以留空。 */
  apiKey: string;
}

const STORAGE_KEY = "git4u.ai";
const MAX_DIFF_CHARS = 16000;
const MAX_FILES = 20;

export function loadAiConfig(): AiConfig | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<AiConfig>;
    const config = {
      endpoint: String(parsed.endpoint ?? "").trim(),
      model: String(parsed.model ?? "").trim(),
      apiKey: String(parsed.apiKey ?? "").trim(),
    };
    return config.endpoint && config.model ? config : null;
  } catch {
    return null;
  }
}

export function saveAiConfig(config: AiConfig): void {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(config));
}

export function clearAiConfig(): void {
  localStorage.removeItem(STORAGE_KEY);
}

export function formatFileDiff(diff: FileDiff): string {
  if (diff.binary) return `--- ${diff.path} (binary)`;
  const lines = diff.hunks.flatMap((hunk) => [
    hunk.header,
    ...hunk.lines.map((line) => {
      const prefix = line.kind === "add" ? "+" : line.kind === "del" ? "-" : " ";
      return `${prefix}${line.content}`;
    }),
  ]);
  return [`--- ${diff.path}`, ...lines].join("\n");
}

/** 根据已暂存的文件生成一条提交信息；只发送到用户配置的接口。 */
export async function generateCommitMessage(
  repoId: string,
  entries: StatusEntry[],
): Promise<string> {
  const config = loadAiConfig();
  if (!config) throw new Error(t("workspace.aiNotConfigured"));

  const diffs = await Promise.all(
    entries.slice(0, MAX_FILES).map((entry) => api.diff(repoId, entry.path, true)),
  );
  const files = entries.map((entry) => entry.path).join("\n");
  const diffText = diffs
    .map(formatFileDiff)
    .join("\n\n")
    .slice(0, MAX_DIFF_CHARS);

  const system =
    language.value === "zh"
      ? "你是 Git 提交信息助手。根据已暂存的代码 diff 生成一条简洁的 Conventional Commits 提交信息。只输出提交信息本身，不要解释，不要代码块。使用简体中文。"
      : "You write concise Conventional Commits messages from staged diffs. Output only the commit message, no explanation, no code fences. Use English.";

  let response: Response;
  try {
    response = await fetch(config.endpoint, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...(config.apiKey ? { Authorization: `Bearer ${config.apiKey}` } : {}),
      },
      body: JSON.stringify({
        model: config.model,
        temperature: 0.2,
        messages: [
          { role: "system", content: system },
          { role: "user", content: `Files:\n${files}\n\nDiff:\n${diffText}` },
        ],
      }),
    });
  } catch {
    throw new Error(t("workspace.aiNetworkError"));
  }

  if (!response.ok) {
    const detail = (await response.text()).slice(0, 500);
    throw new Error(t("workspace.aiHttpError", { status: response.status, detail }));
  }

  let data: unknown;
  try {
    data = await response.json();
  } catch {
    throw new Error(t("workspace.aiEmpty"));
  }
  const message = (data as { choices?: Array<{ message?: { content?: unknown }; text?: unknown }> })
    ?.choices?.[0];
  const raw = message?.message?.content ?? message?.text;
  const text = Array.isArray(raw)
    ? raw.map((part) => (part as { text?: unknown })?.text ?? "").join("")
    : typeof raw === "string"
      ? raw
      : "";
  const cleaned = text.replace(/^```[a-z]*\n?/i, "").replace(/```$/, "").trim();
  if (!cleaned) throw new Error(t("workspace.aiEmpty"));
  return cleaned;
}
