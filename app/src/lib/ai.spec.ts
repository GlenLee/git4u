import { describe, expect, it } from "vitest";
import { buildDiffPayload, normalizeAiEndpoint } from "./ai";
import type { FileDiff } from "@/ipc/types";

function diff(path: string, options: { binary?: boolean; content?: string } = {}): FileDiff {
  return {
    path,
    oldPath: null,
    binary: options.binary ?? false,
    additions: 0,
    deletions: 0,
    hunks: options.content
      ? [
          {
            header: "@@ -1 +1 @@",
            oldStart: 1,
            oldLines: 1,
            newStart: 1,
            newLines: 1,
            lines: [{ kind: "add", oldLineno: null, newLineno: 1, content: options.content }],
          },
        ]
      : [],
  };
}

describe("normalizeAiEndpoint", () => {
  it("只填到 /v1 时补全 chat/completions", () => {
    expect(normalizeAiEndpoint("https://api.xiaomimimo.com/v1/")).toBe(
      "https://api.xiaomimimo.com/v1/chat/completions",
    );
  });

  it("已经是完整地址就保持不变", () => {
    expect(normalizeAiEndpoint(" https://api.openai.com/v1/chat/completions ")).toBe(
      "https://api.openai.com/v1/chat/completions",
    );
  });

  it("空地址保持为空", () => {
    expect(normalizeAiEndpoint("  ")).toBe("");
  });
});

describe("buildDiffPayload", () => {
  it("二进制只留文件名，且不占文本文件的名额", () => {
    const diffs = [
      ...Array.from({ length: 5 }, (_, i) => diff(`image-${i}.png`, { binary: true })),
      ...Array.from({ length: 201 }, (_, i) => diff(`file-${i}.ts`)),
    ];
    const payload = buildDiffPayload(diffs);
    expect(payload).toContain("--- image-0.png (binary)");
    expect(payload).not.toContain("image-0.png\n@@");
    // 201 个文本文件里前 200 个都在，说明二进制没让文本名额缩水。
    expect(payload).toContain("--- file-199.ts");
    expect(payload).not.toContain("--- file-200.ts");
  });

  it("二进制排在文本 diff 前面，不会被总量截断丢掉", () => {
    const payload = buildDiffPayload([diff("file.ts"), diff("logo.png", { binary: true })]);
    expect(payload.indexOf("logo.png")).toBeLessThan(payload.indexOf("file.ts"));
  });

  it("单个超大文件被截断，不影响后面的文件", () => {
    const payload = buildDiffPayload([
      diff("huge.json", { content: "x".repeat(100_000) }),
      diff("small.ts", { content: "const a = 1;" }),
    ]);
    expect(payload.length).toBeLessThan(100_000);
    expect(payload).toContain("--- small.ts");
  });
});
