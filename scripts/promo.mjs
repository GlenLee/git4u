#!/usr/bin/env node
// 用 promo/ 素材拼 1080p 宣传片（需要 ffmpeg 在 PATH）；配音由 scripts/voice.ps1 写入。
// 时间轴：5s 开场标题 → 6 个界面镜头（4.5s）→ 5.5s 片尾，共 33.3s。
// 用法：node scripts/promo.mjs

import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";

const FPS = 30;
const FADE = 0.6;
const OUT = "promo/git4u-promo.mp4";
const FONT = "C\\\\:/Windows/Fonts/msyh.ttc";

// [文件, 秒数, 静态字幕?]
const shots = [
  ["promo/opening.png", 5, null],
  ["promo/shots/1-dashboard.png", 5, "仓库总览：打开就知道状态"],
  ["promo/shots/2-workspace.png", 5, "工作区：文件级暂存，提交前看得清"],
  ["promo/shots/3-history.png", 5, "历史：提交图一眼看懂，还能撤销"],
  ["promo/shots/4-branches.png", 5, "分支：本地、远程、标签一处看清"],
  ["promo/shots/5-tools.png", 5, "工具：体检与密钥扫描，早发现"],
  ["promo/shots/6-settings.png", 5, "设置：凭证进钥匙串，中英双语"],
  ["promo/endcard.jpeg", 6, null],
];

for (const [file] of shots) if (!existsSync(file)) throw new Error(`缺少素材：${file}`);

const total = shots.reduce((sum, s) => sum + s[1], 0) - (shots.length - 1) * FADE;
const args = ["-y"];
for (const [file] of shots) args.push("-i", file);

const filters = shots.map(([, dur, caption], i) => {
  // 界面镜头缓慢推近，开场/片尾保持静态
  const zoom = caption ? "min(zoom+0.0003,1.04)" : "1";
  const box = caption
    ? `,drawbox=x=90:y=878:w=8:h=58:color=0x63e2b7@0.95:t=fill` +
      `,drawtext=fontfile=${FONT}:text='${caption}':x=122:y=886:fontsize=42:fontcolor=0xe8f6f0:shadowcolor=0x000000@0.55:shadowx=0:shadowy=2`
    : "";
  return (
    `[${i}:v]scale=1920:1080:flags=lanczos,` +
    `zoompan=z='${zoom}':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=${Math.round(dur * FPS)}:s=1920x1080:fps=${FPS}` +
    `,setsar=1,format=yuv420p${box}[v${i}]`
  );
});
let last = "v0";
let offset = shots[0][1] - FADE;
for (let i = 1; i < shots.length; i++) {
  const out = `x${i}`;
  filters.push(`[${last}][v${i}]xfade=transition=fade:duration=${FADE}:offset=${offset.toFixed(2)}[${out}]`);
  last = out;
  offset += shots[i][1] - FADE;
}
filters.push(`[${last}]fade=t=in:st=0:d=${FADE},fade=t=out:st=${(total - FADE).toFixed(2)}:d=${FADE}[vout]`);

args.push(
  "-filter_complex", filters.join(";"),
  "-map", "[vout]",
  "-c:v", "libx264", "-crf", "18", "-preset", "medium",
  "-pix_fmt", "yuv420p", "-movflags", "+faststart",
  OUT,
);

execFileSync("ffmpeg", args, { stdio: "inherit" });
console.log(`\n✔ ${OUT}（${total.toFixed(1)}s）`);
