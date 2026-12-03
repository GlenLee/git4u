import { describe, expect, it } from "vitest";
import { formatFileDiff } from "./ai";

describe("ai", () => {
  it("formats staged hunks with diff prefixes", () => {
    const text = formatFileDiff({
      path: "src/a.ts",
      oldPath: null,
      binary: false,
      additions: 1,
      deletions: 1,
      hunks: [
        {
          header: "@@ -1 +1 @@",
          oldStart: 1,
          oldLines: 1,
          newStart: 1,
          newLines: 1,
          lines: [
            { kind: "del", oldLineno: 1, newLineno: null, content: "old" },
            { kind: "add", oldLineno: null, newLineno: 1, content: "new" },
          ],
        },
      ],
    });
    expect(text).toBe("--- src/a.ts\n@@ -1 +1 @@\n-old\n+new");
  });

  it("marks binary files", () => {
    expect(
      formatFileDiff({
        path: "assets/logo.png",
        oldPath: null,
        binary: true,
        additions: 0,
        deletions: 0,
        hunks: [],
      }),
    ).toBe("--- assets/logo.png (binary)");
  });
});
