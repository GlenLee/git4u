export interface CommitType {
  name: string;
  prefix: string;
}

export const DEFAULT_COMMIT_TYPES: CommitType[] = [
  { name: "feat", prefix: "➕" },
  { name: "fix", prefix: "🛠️" },
  { name: "docs", prefix: "📝" },
  { name: "style", prefix: "💄" },
  { name: "refactor", prefix: "♻️" },
  { name: "test", prefix: "✅" },
  { name: "chore", prefix: "🔧" },
];

/** 把首行换成所选类型的前缀；已有的已知前缀（如 `feat:`）会先被替换。 */
export function withCommitPrefix(
  message: string,
  type: CommitType,
  types: CommitType[],
): string {
  const prefix = type.prefix.trim();
  if (!prefix) return message;
  const [first = "", ...rest] = message.split("\n");
  const known = types.flatMap((item) => {
    const name = item.name.trim();
    return [item.prefix.trim(), ...(name ? [`${name}:`] : [])].filter(Boolean);
  });
  let text = first.trimStart();
  const hit = known.find((item) => text.toLowerCase().startsWith(item.toLowerCase()));
  if (hit) text = text.slice(hit.length).trimStart();
  return [`${prefix} ${text}`, ...rest].join("\n");
}
