export interface CommitType {
  name: string;
  prefix: string;
  /** 提交面板展示的名称；留空时用 name 的本地化文案。 */
  label?: string;
}

export const DEFAULT_COMMIT_TYPES: CommitType[] = [
  { name: "feat", prefix: "➕" },
  { name: "fix", prefix: "🩹" },
  { name: "refa", prefix: "🛠️" },
  { name: "doc", prefix: "📃" },
  { name: "sty", prefix: "🎨" },
  { name: "test", prefix: "🔥" },
  { name: "chore", prefix: "🔧" },
  { name: "perf", prefix: "⚡" },
  { name: "build", prefix: "📦" },
  { name: "release", prefix: "🎉" },
];

const PREVIOUS_DEFAULT_COMMIT_TYPES: CommitType[][] = [
  [
    { name: "feat", prefix: "➕" },
    { name: "fix", prefix: "🛠️" },
    { name: "docs", prefix: "📝" },
    { name: "style", prefix: "💄" },
    { name: "refactor", prefix: "♻️" },
    { name: "test", prefix: "✅" },
    { name: "chore", prefix: "🔧" },
  ],
  [
    { name: "feat", prefix: "➕" },
    { name: "fix", prefix: "🩹" },
    { name: "refa", prefix: "🛠️" },
    { name: "doc", prefix: "📃" },
    { name: "sty", prefix: "🎨" },
    { name: "test", prefix: "🔥" },
    { name: "perf", prefix: "⚡" },
    { name: "build", prefix: "📦" },
    { name: "release", prefix: "🎉" },
  ],
];

/** 只是旧版默认值就升级；用户改过的列表原样保留。 */
export function migrateCommitTypes(types: CommitType[]): CommitType[] {
  const isPreviousDefault = PREVIOUS_DEFAULT_COMMIT_TYPES.some(
    (previous) =>
      types.length === previous.length &&
      types.every(
        (item, index) =>
          previous[index]?.name === item.name && previous[index].prefix === item.prefix,
      ),
  );
  return isPreviousDefault ? DEFAULT_COMMIT_TYPES.map((item) => ({ ...item })) : types;
}

/** AI 常用 Conventional Commits 名称到配置里短名称的映射。 */
const TYPE_ALIASES: Record<string, string> = {
  docs: "doc",
  style: "sty",
  refactor: "refa",
};

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** 类型前缀（含可选的 scope）；AI 常输出全角括号和冒号。 */
function typePrefixPattern(name: string): string {
  return `${escapeRegExp(name)}(?:[（(][^）)]*[）)])?[:：]`;
}

/** 实际插入的前缀：图标或 `类型:` 文字，由设置决定。 */
export function commitTypePrefix(type: CommitType, icons: boolean): string {
  if (icons) return type.prefix.trim();
  const name = type.name.trim();
  return name ? `${name}:` : "";
}

/** 把首行换成所选类型的前缀；已有的已知前缀（含 `feat(ui):`）会先被替换。 */
export function withCommitPrefix(
  message: string,
  type: CommitType,
  types: CommitType[],
  icons = true,
): string {
  const prefix = commitTypePrefix(type, icons);
  if (!prefix) return message;
  const [first = "", ...rest] = message.split("\n");
  const known = types.flatMap((item) => {
    const name = item.name.trim();
    const itemPrefix = item.prefix.trim();
    const aliases = Object.entries(TYPE_ALIASES)
      .filter(([, target]) => target === name.toLowerCase())
      .map(([alias]) => typePrefixPattern(alias));
    return [
      ...(itemPrefix ? [escapeRegExp(itemPrefix)] : []),
      ...(name ? [typePrefixPattern(name)] : []),
      ...aliases,
    ];
  });
  let text = first.trimStart();
  const hit = known.find((pattern) => new RegExp(`^${pattern}`, "i").test(text));
  if (hit) text = text.replace(new RegExp(`^${hit}`, "i"), "").trimStart();
  return [`${prefix} ${text}`, ...rest].join("\n");
}

/** AI 生成的信息如果每行带 `feat:` / `fix(scope):`，逐行套用同名的已配置前缀。 */
export function applyMatchingCommitPrefix(
  message: string,
  types: CommitType[],
  icons = true,
): string {
  return message
    .split("\n")
    .map((line) => {
      const match = /^\s*([A-Za-z][\w-]*)(?:[（(][^）)]*[）)])?[:：]/.exec(line);
      if (!match) return line;
      const name = (TYPE_ALIASES[match[1].toLowerCase()] ?? match[1]).toLowerCase();
      const type = types.find((item) => item.name.trim().toLowerCase() === name);
      return type ? withCommitPrefix(line, type, types, icons) : line;
    })
    .join("\n");
}
