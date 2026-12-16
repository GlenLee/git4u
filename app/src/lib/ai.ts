import { api, notifyAiConfigChanged } from "@/ipc";
import type { ConflictSides, FileDiff, StatusEntry } from "@/ipc/types";
import { language, t } from "@/lib/i18n";
import { loadUiSettings } from "@/stores/repo";

/** 主流接口协议；自定义表示地址原样使用（请求体按 OpenAI chat/completions 格式）。 */
export type AiApiStyle = "openai" | "responses" | "anthropic" | "gemini" | "custom";

export interface AiConfig {
  apiStyle: AiApiStyle;
  /** 接口地址；按 apiStyle 自动补全成完整地址，自定义则原样使用。 */
  endpoint: string;
  model: string;
  /** 本地接口可以留空。 */
  apiKey: string;
}

const API_STYLES: AiApiStyle[] = ["openai", "responses", "anthropic", "gemini", "custom"];

/** 各协议的地址示例，设置页与首次向导共用。 */
export const AI_ENDPOINT_PLACEHOLDERS: Record<AiApiStyle, string> = {
  openai: "https://api.xiaomimimo.com/v1",
  responses: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com/v1",
  gemini: "https://generativelanguage.googleapis.com/v1beta",
  custom: "https://example.com/v1/chat/completions",
};

const STORAGE_KEY = "git4u.ai";
/** 文本 diff 的文件数上限；二进制文件只发文件名，不占名额。 */
const MAX_FILES = 200;
/** 单次发送的 diff 总字符上限，256K 对 128K 上下文的模型也够用。 */
const MAX_DIFF_CHARS = 256_000;
/** 单个文件的 diff 上限，避免一个生成的锁文件挤掉其他所有文件。 */
const MAX_FILE_DIFF_CHARS = 16_000;
const DIFF_CONCURRENCY = 16;
/** 三方内容合计上限；超了直接拒绝，绝不截断后写回（截断会丢代码）。 */
const MAX_CONFLICT_CHARS = 160_000;
/** 按协议补全地址：chat/completions、responses、messages、Gemini generateContent；自定义原样。 */
export function normalizeAiEndpoint(
  endpoint: string,
  apiStyle: AiApiStyle = "openai",
  model = "",
): string {
  let url = endpoint.trim().replace(/\/+$/, "");
  if (!url) return "";
  if (apiStyle === "custom") return url;
  // 切换协议时先去掉上一协议的路径后缀，避免拼成 .../chat/completions/messages。
  url = url
    .replace(/\/chat\/completions$/i, "")
    .replace(/\/responses$/i, "")
    .replace(/\/messages$/i, "")
    .replace(/\/models\/[^/]+:generateContent$/i, "");
  switch (apiStyle) {
    case "responses":
      return `${url}/responses`;
    case "anthropic":
      return `${url}/messages`;
    case "gemini":
      return model.trim() ? `${url}/models/${model.trim()}:generateContent` : url;
    default:
      return `${url}/chat/completions`;
  }
}

function normalizeAiConfig(value: Partial<AiConfig>): AiConfig {
  const apiStyle = API_STYLES.includes(value.apiStyle as AiApiStyle)
    ? (value.apiStyle as AiApiStyle)
    : "openai";
  const model = String(value.model ?? "").trim();
  return {
    apiStyle,
    endpoint: normalizeAiEndpoint(String(value.endpoint ?? ""), apiStyle, model),
    model,
    apiKey: String(value.apiKey ?? "").trim(),
  };
}

export function loadAiConfig(): AiConfig | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return null;
    const config = normalizeAiConfig(JSON.parse(raw) as Partial<AiConfig>);
    return config.endpoint && config.model ? config : null;
  } catch {
    return null;
  }
}

export function saveAiConfig(config: AiConfig): void {
  const normalized = normalizeAiConfig(config);
  localStorage.setItem(STORAGE_KEY, JSON.stringify(normalized));
  // 主窗口用它自己的 localStorage 读配置，跨窗口写入不一定立刻可见。
  void notifyAiConfigChanged(normalized);
}

export function clearAiConfig(): void {
  localStorage.removeItem(STORAGE_KEY);
  void notifyAiConfigChanged(null);
}

/** 收到设置窗口的配置后在自己窗口落盘，之后 loadAiConfig() 才读得到。 */
export function applyAiConfig(value: unknown): void {
  if (value && typeof value === "object") {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(normalizeAiConfig(value as Partial<AiConfig>)));
  } else {
    localStorage.removeItem(STORAGE_KEY);
  }
}

/** 每个文件一次 git diff，分批并发，避免几百个进程同时起。 */
async function mapChunks<T, R>(
  items: T[],
  size: number,
  fn: (item: T) => Promise<R>,
): Promise<R[]> {
  const results: R[] = [];
  for (let index = 0; index < items.length; index += size) {
    results.push(...(await Promise.all(items.slice(index, index + size).map(fn))));
  }
  return results;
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

/**
 * 拼出发给模型的 diff：二进制只留文件名、排在最前且不占文件名额，
 * 保证它们不会被后面的总量截断掉。
 */
export function buildDiffPayload(diffs: FileDiff[]): string {
  const binaries = diffs.filter((diff) => diff.binary).map(formatFileDiff);
  const texts = diffs
    .filter((diff) => !diff.binary)
    .slice(0, MAX_FILES)
    .map((diff) => formatFileDiff(diff).slice(0, MAX_FILE_DIFF_CHARS));
  return [...binaries, ...texts].join("\n\n").slice(0, MAX_DIFF_CHARS);
}

/** 按所选协议拼出请求的地址、鉴权头和请求体。 */
export function buildAiRequest(
  config: AiConfig,
  system: string,
  user: string,
): { url: string; headers: Record<string, string>; body: Record<string, unknown> } {
  const url = normalizeAiEndpoint(config.endpoint, config.apiStyle, config.model);
  const headers: Record<string, string> = { "Content-Type": "application/json" };
  switch (config.apiStyle) {
    case "responses":
      if (config.apiKey) headers.Authorization = `Bearer ${config.apiKey}`;
      return {
        url,
        headers,
        body: {
          model: config.model,
          instructions: system,
          input: user,
          max_output_tokens: 4096,
          // Responses 默认会在服务端保存响应，diff 不上传留存更稳妥。
          store: false,
        },
      };
    case "anthropic":
      if (config.apiKey) headers["x-api-key"] = config.apiKey;
      headers["anthropic-version"] = "2023-06-01";
      return {
        url,
        headers,
        body: {
          model: config.model,
          max_tokens: 4096,
          system,
          messages: [{ role: "user", content: user }],
        },
      };
    case "gemini":
      if (config.apiKey) headers["x-goog-api-key"] = config.apiKey;
      return {
        url,
        headers,
        body: {
          systemInstruction: { parts: [{ text: system }] },
          contents: [{ role: "user", parts: [{ text: user }] }],
          generationConfig: { maxOutputTokens: 4096 },
        },
      };
    default:
      // OpenAI 协议和自定义都用 chat/completions 的请求体。
      if (config.apiKey) headers.Authorization = `Bearer ${config.apiKey}`;
      return {
        url,
        headers,
        body: {
          model: config.model,
          messages: [
            { role: "system", content: system },
            { role: "user", content: user },
          ],
        },
      };
  }
}

/** 从各协议的响应里取出正文。 */
export function completionText(data: unknown, apiStyle: AiApiStyle): string {
  if (apiStyle === "responses") {
    const response = data as {
      output_text?: unknown;
      output?: Array<{ content?: Array<{ text?: unknown }> }>;
    };
    if (typeof response?.output_text === "string") return response.output_text;
    return (response?.output ?? [])
      .flatMap((item) => item.content ?? [])
      .map((part) => (typeof part.text === "string" ? part.text : ""))
      .join("");
  }
  if (apiStyle === "anthropic") {
    const content = (data as { content?: Array<{ type?: string; text?: unknown }> })?.content ?? [];
    return content.map((part) => (typeof part.text === "string" ? part.text : "")).join("");
  }
  if (apiStyle === "gemini") {
    const parts =
      (data as { candidates?: Array<{ content?: { parts?: Array<{ text?: unknown }> } }> })
        ?.candidates?.[0]?.content?.parts ?? [];
    return parts.map((part) => (typeof part.text === "string" ? part.text : "")).join("");
  }
  const message = (data as { choices?: Array<{ message?: { content?: unknown }; text?: unknown }> })
    ?.choices?.[0];
  const raw = message?.message?.content ?? message?.text;
  return Array.isArray(raw)
    ? raw.map((part) => (typeof (part as { text?: unknown })?.text === "string" ? (part as { text: string }).text : "")).join("")
    : typeof raw === "string"
      ? raw
      : "";
}

/** 发送一次请求，返回解析后的 JSON。错误统一转成可展示的文案。 */
async function requestCompletion(config: AiConfig, system: string, user: string): Promise<unknown> {
  const request = buildAiRequest(config, system, user);
  let response: Response;
  try {
    response = await fetch(request.url, {
      method: "POST",
      // 接口不响应时不要让按钮一直转圈；1MB 的输入比默认 60s 慢，放宽到 120s。
      signal: AbortSignal.timeout(120_000),
      headers: request.headers,
      body: JSON.stringify(request.body),
    });
  } catch {
    throw new Error(t("workspace.aiNetworkError"));
  }

  if (!response.ok) {
    const detail = (await response.text()).slice(0, 500);
    throw new Error(t("workspace.aiHttpError", { status: response.status, detail }));
  }

  try {
    return await response.json();
  } catch {
    throw new Error(t("workspace.aiEmpty"));
  }
}

/** 内置提示词；设置里留空时用它。 */
export function defaultSystemPrompt(): string {
  return language.value === "zh"
    ? "根据暂存 diff 生成提交信息：面向业务，带功能名；一行一项改动，同类合并；仅保留关键技术变更，格式、注释、重命名等细碎改动合并或省略；每行简短一句话，以 feat:/fix:/docs: 等类型前缀开头，按类型排序。示例：feat: 仓库列表支持按名称过滤。仅输出提交信息，无额外说明、无代码块，简体中文。"
    : "Generate commit messages from the staged diff: business-oriented with feature names; one change per line, consolidate similar changes; keep only key technical changes, consolidate or omit trivial changes including formatting, comments and renames; each line is a short sentence prefixed with types such as feat:/fix:/docs:, sorted by type. Example: feat: support filtering repository list by name. Output only commit messages, no extra explanations or code blocks. Use English.";
}

/** 设置 → 自动化 里改过的提示词优先，留空用内置的。 */
function systemPrompt(): string {
  return loadUiSettings().aiPrompt.trim() || defaultSystemPrompt();
}

/** 用和生成时相同结构的请求验证接口地址、模型和 API Key 是否可用。 */
export async function testAiConnection(config: AiConfig): Promise<void> {
  await requestCompletion(config, systemPrompt(), "ping");
}

/** 模型常把结果包进 Markdown 代码块；去掉最外层围栏（内容本身不动）。 */
export function stripCodeFence(text: string): string {
  return text.replace(/^```[a-z]*\n?/i, "").replace(/```\s*$/, "");
}

/** 根据已暂存的文件生成一条提交信息；只发送到用户配置的接口。 */
export async function generateCommitMessage(
  repoId: string,
  entries: StatusEntry[],
): Promise<string> {
  const config = loadAiConfig();
  if (!config) throw new Error(t("workspace.aiNotConfigured"));

  const diffs = await mapChunks(entries, DIFF_CONCURRENCY, (entry) =>
    api.diff(repoId, entry.path, true, true),
  );
  const files = entries.map((entry) => entry.path).join("\n");
  const diffText = buildDiffPayload(diffs);

  const system = systemPrompt();

  const data = await requestCompletion(config, system, `Files:\n${files}\n\nDiff:\n${diffText}`);
  const cleaned = stripCodeFence(completionText(data, config.apiStyle)).trim();
  if (!cleaned) throw new Error(t("workspace.aiEmpty"));
  return cleaned;
}

/** 让模型把冲突三方合并成完整文件内容；只发送到用户配置的接口。 */
export async function mergeConflictWithAi(
  path: string,
  sides: ConflictSides,
): Promise<string> {
  const config = loadAiConfig();
  if (!config) throw new Error(t("workspace.aiNotConfigured"));
  if (sides.binary || sides.truncated) throw new Error(t("conflict.s3.aiTooBig"));

  const system =
    language.value === "zh"
      ? "你是 Git 合并冲突处理助手。根据 base、ours、theirs 三段内容，输出合并后的完整文件：保留双方各自的改动意图，去掉冲突标记，不要丢功能。只输出文件内容本身，不要解释，不要 Markdown 代码块。"
      : "You resolve Git merge conflicts. Merge base, ours and theirs into the complete resolved file: keep both sides' intent, remove conflict markers, drop nothing important. Output only the file content, no explanation and no Markdown fences.";

  const total =
    (sides.base?.length ?? 0) + (sides.ours?.length ?? 0) + (sides.theirs?.length ?? 0);
  if (total > MAX_CONFLICT_CHARS) throw new Error(t("conflict.s3.aiTooBig"));

  const user = [
    `File: ${path}`,
    "<<< BASE >>>",
    sides.base ?? "",
    "<<< OURS >>>",
    sides.ours ?? "",
    "<<< THEIRS >>>",
    sides.theirs ?? "",
  ].join("\n");

  const data = await requestCompletion(config, system, user);
  const merged = stripCodeFence(completionText(data, config.apiStyle)).trimEnd();
  if (!merged.trim()) throw new Error(t("workspace.aiEmpty"));
  return merged;
}
