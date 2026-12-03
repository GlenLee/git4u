#!/usr/bin/env node
// 发布脚本：改版本 → 构建安装包 → 提交打标签 → 推送 → 建 GitHub Release
// 用法：node scripts/release.mjs 0.2.0
// 依赖：pnpm、cargo/tauri、gh（已登录）、git 工作区干净

import { execSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const target = process.argv[2];
const root = execSync("git rev-parse --show-toplevel", { encoding: "utf8" }).trim();
process.chdir(root);

function run(cmd) {
  console.log(`\n$ ${cmd}`);
  execSync(cmd, { stdio: "inherit" });
}
const out = (cmd) => execSync(cmd, { encoding: "utf8" }).trim();
const fail = (msg) => {
  console.error(`\n✖ ${msg}`);
  process.exit(1);
};
const has = (cmd) => {
  try {
    execSync(cmd, { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
};

if (!target || !/^\d+\.\d+\.\d+$/.test(target)) fail("用法：node scripts/release.mjs <x.y.z>");

const files = {
  cargo: "rust/Cargo.toml",
  pkg: "app/package.json",
  tauri: "app/src-tauri/tauri.conf.json",
};
const read = (f) => readFileSync(f, "utf8");
const current = read(files.cargo).match(/^version = "(.+)"$/m)[1];
if (current === target) console.log(`版本已是 ${target}，继续发布流程`);
else if (!(current.localeCompare(target, undefined, { numeric: true }) < 0)) fail(`当前版本 ${current} 不小于 ${target}`);

// 版本变更前工作区必须干净；允许重跑时只脏版本文件
const dirty = out("git status --porcelain").split("\n").filter(Boolean);
const onlyVersions = dirty.every((l) =>
  [...Object.values(files), "rust/Cargo.lock"].some((f) => l.slice(3).replace(/^"|"$/g, "") === f),
);
if (dirty.length && !(current === target && onlyVersions)) fail("工作区不干净，先提交或 stash 再发布");

if (!out("git tag").split("\n").includes(`v${target}`) && current !== target) {
  console.log(`\n版本 ${current} → ${target}`);
  for (const f of [files.cargo, files.pkg, files.tauri]) {
    const src = read(f);
    const next = src.replace(/^(\s*)"version":\s*"[^"]+"/m, `$1"version": "${target}"`).replace(/^version = "(.+)"$/m, `version = "${target}"`);
    if (src === next) fail(`${f} 里找不到版本号`);
    writeFileSync(f, next);
  }
}

// 构建：tauri 内部会跑 pnpm build（vue-tsc + vite）
run("pnpm --dir app tauri build");

// 收集安装包
const bundleDir = "rust/target/release/bundle";
if (!existsSync(bundleDir)) fail("找不到构建产物：" + bundleDir);
const dest = join("release", `v${target}`);
mkdirSync(dest, { recursive: true });
const artifacts = [];
const walk = (dir) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, entry.name);
    if (entry.isDirectory()) walk(p);
    else if (/\.(msi|exe|dmg|deb|rpm|appimage|AppImage)$/i.test(entry.name)) artifacts.push(p);
  }
};
walk(bundleDir);
if (!artifacts.length) fail("构建目录里没有安装包");
for (const a of artifacts) copyFileSync(a, join(dest, a.split(/[\\/]/).pop()));
const sums = artifacts
  .map((a) => `${createHash("sha256").update(readFileSync(a)).digest("hex")}  ${a.split(/[\\/]/).pop()}`)
  .join("\n");
writeFileSync(join(dest, "SHA256SUMS"), sums + "\n");
console.log(`\n安装包已收集到 ${dest}（${artifacts.length} 个）`);

// 提交版本号、打标签
if (!out("git tag").split("\n").includes(`v${target}`)) {
  run(`git add ${Object.values(files).join(" ")} rust/Cargo.lock`);
  run(`git commit -m "release v${target}"`);
  run(`git tag -a v${target} -m "Git4U v${target}"`);
}

// 推送并发布
const prev = out("git tag --sort=-v:refname")
  .split("\n")
  .filter((t) => t && t !== `v${target}`)[0];
const notes = out(`git log --oneline --no-merges ${prev ? prev + ".." : ""}HEAD`)
  .split("\n")
  .filter((l) => l && !l.includes(`release v${target}`))
  .map((l) => `- ${l}`)
  .join("\n");
const notesFile = join(dest, "RELEASE_NOTES.md");
writeFileSync(notesFile, `## Git4U v${target}\n\n${notes || "- 首个版本"}\n`);

run("git push origin HEAD --follow-tags");
if (has("gh --version")) {
  run(`gh release create v${target} ${artifacts.map((a) => `"${join(dest, a.split(/[\\/]/).pop())}"`).join(" ")} --title "Git4U v${target}" --notes-file "${notesFile}"`);
  console.log(`\n✔ 已发布 Git4U v${target}`);
} else {
  console.log(`\n安装包与标签已就绪。安装 GitHub CLI 后执行：\ngh release create v${target} "${dest}"/* --title "Git4U v${target}" --notes-file "${notesFile}"`);
}
