import { afterEach, describe, expect, it } from "vitest";
import { setLanguage } from "./i18n";
import { describeError, midStateGuide, suggestionHint } from "./problems";

afterEach(() => setLanguage("zh"));

describe("problems", () => {
  it("keeps the structured error details", () => {
    const description = describeError({
      kind: "authFailed",
      human: "远端认证失败",
      causeChain: ["fatal: Authentication failed"],
      suggestions: [
        { label: "更新凭证", risk: "safe", action: "credentials.update", target: "c123" },
      ],
      cliEquivalent: "git fetch",
    });
    expect(description.kind).toBe("authFailed");
    expect(description.title).toBe("认证失败");
    expect(description.reason).toContain("凭证或 Token 过期");
    expect(description.causes).toEqual(["fatal: Authentication failed"]);
    expect(description.cli).toBe("git fetch");
    expect(description.suggestions).toHaveLength(1);
    expect(description.suggestions[0].target).toBe("c123");
  });

  it("falls back to the raw message and first cause line", () => {
    expect(describeError(new Error("boom")).title).toBe("boom");
    expect(describeError("plain").title).toBe("plain");
    expect(describeError(null).causes).toEqual([]);
    expect(
      describeError({ kind: "commandFailed", human: "", causeChain: ["\n fatal: denied\nmore"] })
        .reason,
    ).toBe("fatal: denied");
  });

  it("localizes reasons and hints into the current language", () => {
    setLanguage("en");
    const description = describeError({
      kind: "checkoutConflict",
      human: "工作区有未提交改动",
      causeChain: [],
      suggestions: [],
      cliEquivalent: null,
    });
    expect(description.reason).toContain("Commit or stash");
    expect(
      suggestionHint({ label: "取消切换", risk: "safe", action: "manual" }, "checkoutConflict"),
    ).toBe("Commit or stash your local changes before switching branches.");
    expect(
      suggestionHint({ label: "查看审计", risk: "caution", action: "push.audit" }, null),
    ).toContain("push audit");
    expect(
      suggestionHint({ label: "刷新后重试", risk: "safe", action: "repo.refresh" }, null),
    ).toBe("Refresh status");
  });

  it("maps mid-states to copyable commands and a translated label", () => {
    const rebase = midStateGuide("rebase");
    expect(rebase.continueCmd).toBe("git rebase --continue");
    expect(rebase.abortCmd).toBe("git rebase --abort");

    setLanguage("en");
    expect(midStateGuide("rebase").label).toBe("Rebase in progress");
    expect(midStateGuide("cherryPick").abortCmd).toBe("git cherry-pick --abort");
    expect(midStateGuide("unknown").statusCmd).toBe("git status");
  });
});
