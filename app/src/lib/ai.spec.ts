import { describe, expect, it } from "vitest";
import { buildAiRequest, buildDiffPayload, completionText, normalizeAiEndpoint, stripCodeFence } from "./ai";
import type { AiConfig } from "./ai";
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

  it("OpenAI Responses 补全 responses", () => {
    expect(normalizeAiEndpoint("https://api.openai.com/v1", "responses")).toBe(
      "https://api.openai.com/v1/responses",
    );
    expect(
      normalizeAiEndpoint("https://api.openai.com/v1/chat/completions", "responses"),
    ).toBe("https://api.openai.com/v1/responses");
  });

  it("Anthropic 补全 messages", () => {
    expect(normalizeAiEndpoint("https://api.anthropic.com/v1", "anthropic")).toBe(
      "https://api.anthropic.com/v1/messages",
    );
  });

  it("Gemini 用模型名补全 generateContent", () => {
    expect(
      normalizeAiEndpoint(
        "https://generativelanguage.googleapis.com/v1beta",
        "gemini",
        "gemini-2.0-flash",
      ),
    ).toBe(
      "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:generateContent",
    );
  });

  it("切换协议时会替换旧路径后缀", () => {
    expect(normalizeAiEndpoint("https://api.anthropic.com/v1/chat/completions", "anthropic")).toBe(
      "https://api.anthropic.com/v1/messages",
    );
  });

  it("自定义原样使用地址", () => {
    expect(normalizeAiEndpoint("https://example.com/custom", "custom")).toBe(
      "https://example.com/custom",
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

describe("buildAiRequest", () => {
  const base: AiConfig = {
    apiStyle: "openai",
    endpoint: "https://api.example.com/v1",
    model: "m",
    apiKey: "k",
  };

  it("OpenAI 用 Bearer 和 system 消息", () => {
    const request = buildAiRequest(base, "sys", "user");
    expect(request.url).toBe("https://api.example.com/v1/chat/completions");
    expect(request.headers.Authorization).toBe("Bearer k");
    expect((request.body as { messages: Array<{ role: string }> }).messages[0].role).toBe("system");
  });

  it("OpenAI Responses 用 instructions 和 input", () => {
    const request = buildAiRequest(
      { ...base, apiStyle: "responses", endpoint: "https://api.openai.com/v1" },
      "sys",
      "user",
    );
    expect(request.url).toBe("https://api.openai.com/v1/responses");
    expect(request.headers.Authorization).toBe("Bearer k");
    expect(request.body.instructions).toBe("sys");
    expect(request.body.input).toBe("user");
  });

  it("Anthropic 用 x-api-key，system 放在顶层", () => {
    const request = buildAiRequest(
      { ...base, apiStyle: "anthropic", endpoint: "https://api.anthropic.com/v1" },
      "sys",
      "user",
    );
    expect(request.headers["x-api-key"]).toBe("k");
    expect(request.body.system).toBe("sys");
    expect(
      (request.body as { messages: Array<{ content: string }> }).messages[0].content,
    ).toBe("user");
  });

  it("Gemini 用 contents 和 systemInstruction", () => {
    const request = buildAiRequest(
      {
        ...base,
        apiStyle: "gemini",
        endpoint: "https://generativelanguage.googleapis.com/v1beta",
      },
      "sys",
      "user",
    );
    expect(request.url).toBe(
      "https://generativelanguage.googleapis.com/v1beta/models/m:generateContent",
    );
    expect(request.headers["x-goog-api-key"]).toBe("k");
    expect(
      (request.body as { systemInstruction: { parts: Array<{ text: string }> } })
        .systemInstruction.parts[0].text,
    ).toBe("sys");
  });
});

describe("stripCodeFence", () => {
  it("去掉模型返回的 Markdown 围栏，保留内容原样", () => {
    expect(stripCodeFence("```ts\nconst a = 1;\n```")).toBe("const a = 1;\n");
    expect(stripCodeFence("```\nif (a) {\n  b();\n}\n```\n")).toBe("if (a) {\n  b();\n}\n");
    expect(stripCodeFence("plain text")).toBe("plain text");
  });
});

describe("completionText", () => {
  it("解析各协议的响应", () => {
    expect(completionText({ choices: [{ message: { content: "a" } }] }, "openai")).toBe("a");
    expect(completionText({ content: [{ type: "text", text: "b" }] }, "anthropic")).toBe("b");
    expect(
      completionText({ candidates: [{ content: { parts: [{ text: "c" }] } }] }, "gemini"),
    ).toBe("c");
    expect(
      completionText(
        { output: [{ content: [{ type: "output_text", text: "d" }] }] },
        "responses",
      ),
    ).toBe("d");
    expect(completionText({ output_text: "e" }, "responses")).toBe("e");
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
