/** 生成锚定仓库根目录的 .gitignore 规则，并转义通配符与空白避免扩大匹配范围。 */
export function ignoreRuleForPath(path: string, isDir = false): string {
  const trimmed = path.replace(/^\/+|\/+$/g, "");
  const escaped = trimmed
    .replace(/[\\*?[\]]/g, "\\$&")
    .replace(/ /g, "\\ ");
  return `/${escaped}${isDir ? "/" : ""}`;
}
