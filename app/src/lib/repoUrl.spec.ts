import { describe, expect, it } from "vitest";
import { repoNameFromUrl } from "./repoUrl";

describe("repoNameFromUrl", () => {
  it("derives a folder name from common Git URLs", () => {
    expect(repoNameFromUrl("https://example.com/team/repo.git")).toBe("repo");
    expect(repoNameFromUrl("git@example.com:team/repo.git")).toBe("repo");
    expect(repoNameFromUrl("https://example.com/team/repo/")).toBe("repo");
    expect(repoNameFromUrl("C:\\work\\repo")).toBe("repo");
  });

  it("rejects empty and traversal-only names", () => {
    expect(repoNameFromUrl("   ")).toBe("");
    expect(repoNameFromUrl("https://example.com/team/..")).toBe("");
    expect(repoNameFromUrl("https://example.com/team/.")).toBe("");
  });
});
