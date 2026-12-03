import type { HLJSApi } from "highlight.js";

const MAX_CHARS = 100 * 1024;
const MAX_LINES = 4000;

const EXTENSIONS: Record<string, string> = {
  bash: "bash",
  c: "c",
  cc: "cpp",
  cfg: "ini",
  cjs: "javascript",
  conf: "ini",
  cpp: "cpp",
  cs: "csharp",
  css: "css",
  cts: "typescript",
  cxx: "cpp",
  diff: "diff",
  go: "go",
  h: "c",
  hh: "cpp",
  hpp: "cpp",
  htm: "xml",
  html: "xml",
  hxx: "cpp",
  ini: "ini",
  java: "java",
  js: "javascript",
  json: "json",
  jsonc: "json",
  jsx: "javascript",
  md: "markdown",
  markdown: "markdown",
  mk: "makefile",
  mjs: "javascript",
  mts: "typescript",
  patch: "diff",
  php: "php",
  ps1: "powershell",
  psd1: "powershell",
  psm1: "powershell",
  py: "python",
  rb: "ruby",
  rs: "rust",
  scss: "scss",
  sh: "bash",
  sql: "sql",
  svg: "xml",
  toml: "ini",
  ts: "typescript",
  tsx: "typescript",
  vue: "xml",
  xml: "xml",
  yaml: "yaml",
  yml: "yaml",
  zsh: "bash",
};

const FILENAMES: Record<string, string> = {
  dockerfile: "dockerfile",
  makefile: "makefile",
};

let loader: Promise<HLJSApi> | null = null;

function loadHljs(): Promise<HLJSApi> {
  loader ??= import("./highlightLangs").then((module) => module.default);
  return loader;
}

export function languageForPath(path: string): string | null {
  const name = path.split("/").pop()?.toLowerCase() ?? "";
  if (name.startsWith("dockerfile")) return "dockerfile";
  if (FILENAMES[name]) return FILENAMES[name];
  const ext = name.includes(".") ? name.split(".").pop() ?? "" : "";
  return EXTENSIONS[ext] ?? null;
}

/**
 * 返回可直接放进 v-html 的高亮 HTML；不支持的语言或过大文件返回 null，
 * 调用方应回退到纯文本。
 */
export async function highlightCode(path: string, code: string): Promise<string | null> {
  const language = languageForPath(path);
  if (!language || !code || code.length > MAX_CHARS) return null;
  let lines = 1;
  for (let index = 0; index < code.length; index++) {
    if (code.charCodeAt(index) === 10 && ++lines > MAX_LINES) return null;
  }
  try {
    const hljs = await loadHljs();
    return hljs.highlight(code, { language, ignoreIllegals: true }).value;
  } catch {
    return null;
  }
}
