import { describe, expect, it } from "vitest";
import { highlightCode, languageForPath } from "./highlight";

describe("languageForPath", () => {
  it("maps extensions and known filenames", () => {
    expect(languageForPath("src/main.rs")).toBe("rust");
    expect(languageForPath("a/b/component.vue")).toBe("xml");
    expect(languageForPath("config.toml")).toBe("ini");
    expect(languageForPath("Dockerfile.dev")).toBe("dockerfile");
    expect(languageForPath("Makefile")).toBe("makefile");
    expect(languageForPath("LICENSE")).toBeNull();
  });
});

describe("highlightCode", () => {
  it("returns highlighted HTML and escapes source markup", async () => {
    const html = await highlightCode("a.js", 'const x = "<script>alert(1)</script>";');
    expect(html).toContain("hljs-keyword");
    expect(html).not.toContain("<script>");
    expect(html).toContain("&lt;script&gt;");
  });

  it("skips oversized content", async () => {
    expect(await highlightCode("a.rs", "x".repeat(100 * 1024 + 1))).toBeNull();
  });
});
