/** 从 Git URL 推导默认文件夹名；支持 https/ssh/scp 风格与 .git 后缀。 */
export function repoNameFromUrl(url: string): string {
  const cleaned = url
    .trim()
    .replace(/[\\/]+$/, "")
    .replace(/\.git$/i, "");
  if (!cleaned) return "";
  const name = cleaned.split(/[\\/:]/).filter(Boolean).pop() ?? "";
  return name === "." || name === ".." ? "" : name;
}
