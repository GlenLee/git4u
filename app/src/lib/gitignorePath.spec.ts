import { describe, expect, it } from "vitest";
import { ignoreRuleForPath } from "./gitignorePath";

describe("ignoreRuleForPath", () => {
  it("anchors files and directories to the repo root", () => {
    expect(ignoreRuleForPath("node_modules", true)).toBe("/node_modules/");
    expect(ignoreRuleForPath("src/app.ts")).toBe("/src/app.ts");
    expect(ignoreRuleForPath("/dir/sub/", true)).toBe("/dir/sub/");
  });

  it("escapes glob metacharacters, backslashes and spaces", () => {
    expect(ignoreRuleForPath("src/a b[1]*?.ts")).toBe("/src/a\\ b\\[1\\]\\*\\?.ts");
    expect(ignoreRuleForPath("dir\\file.txt")).toBe("/dir\\\\file.txt");
  });
});
