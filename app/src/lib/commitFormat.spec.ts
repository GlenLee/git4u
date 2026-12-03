import { describe, expect, it } from "vitest";
import {
  applyMatchingCommitPrefix,
  DEFAULT_COMMIT_TYPES,
  migrateCommitTypes,
  withCommitPrefix,
} from "./commitFormat";

const feat = DEFAULT_COMMIT_TYPES[0];
const fix = DEFAULT_COMMIT_TYPES[1];

describe("withCommitPrefix", () => {
  it("inserts a prefix into an empty message", () => {
    expect(withCommitPrefix("", feat, DEFAULT_COMMIT_TYPES)).toBe("➕ ");
  });

  it("replaces a conventional type prefix", () => {
    expect(withCommitPrefix("feat: add login", fix, DEFAULT_COMMIT_TYPES)).toBe(
      "🩹 add login",
    );
  });

  it("replaces another configured prefix", () => {
    expect(withCommitPrefix("➕ add login", fix, DEFAULT_COMMIT_TYPES)).toBe(
      "🩹 add login",
    );
  });

  it("keeps the body and unrelated first lines", () => {
    expect(withCommitPrefix("plain subject\n\n- detail", feat, DEFAULT_COMMIT_TYPES)).toBe(
      "➕ plain subject\n\n- detail",
    );
  });

  it("replaces a conventional type with a scope", () => {
    expect(withCommitPrefix("feat(ui): add login", fix, DEFAULT_COMMIT_TYPES)).toBe(
      "🩹 add login",
    );
  });
  it("uses the type name as prefix when icons are off", () => {
    const chore = DEFAULT_COMMIT_TYPES.find((item) => item.name === "chore")!;
    expect(withCommitPrefix("🔧 bump deps", chore, DEFAULT_COMMIT_TYPES, false)).toBe(
      "chore: bump deps",
    );
    expect(applyMatchingCommitPrefix("docs: update API", DEFAULT_COMMIT_TYPES, false)).toBe(
      "doc: update API",
    );
  });
});

describe("applyMatchingCommitPrefix", () => {
  it("matches full-width scope and colon from Chinese AI output", () => {
    expect(applyMatchingCommitPrefix("chore（依赖）：升级", DEFAULT_COMMIT_TYPES)).toBe(
      "🔧 升级",
    );
  });

  it("applies the configured prefix for the generated type", () => {
    expect(applyMatchingCommitPrefix("feat: add login", DEFAULT_COMMIT_TYPES)).toBe(
      "➕ add login",
    );
    expect(applyMatchingCommitPrefix("fix(ui): crash\n\n- detail", DEFAULT_COMMIT_TYPES)).toBe(
      "🩹 crash\n\n- detail",
    );
    expect(applyMatchingCommitPrefix("perf: cache reads", DEFAULT_COMMIT_TYPES)).toBe(
      "⚡ cache reads",
    );
    expect(applyMatchingCommitPrefix("chore: bump deps", DEFAULT_COMMIT_TYPES)).toBe(
      "🔧 bump deps",
    );
  });

  it("maps conventional names to the short configured names", () => {
    expect(applyMatchingCommitPrefix("docs: update API", DEFAULT_COMMIT_TYPES)).toBe(
      "📃 update API",
    );
    expect(applyMatchingCommitPrefix("style: format", DEFAULT_COMMIT_TYPES)).toBe(
      "🎨 format",
    );
    expect(applyMatchingCommitPrefix("refactor: extract client", DEFAULT_COMMIT_TYPES)).toBe(
      "🛠️ extract client",
    );
  });

  it("leaves unknown types and plain subjects alone", () => {
    expect(applyMatchingCommitPrefix("wip: scratch", DEFAULT_COMMIT_TYPES)).toBe("wip: scratch");
    expect(applyMatchingCommitPrefix("修复登录问题", DEFAULT_COMMIT_TYPES)).toBe("修复登录问题");
  });

  it("applies the configured prefix on every typed line", () => {
    expect(
      applyMatchingCommitPrefix(
        "feat: add login\nfix(ui): crash\ndocs: notes\nplain detail",
        DEFAULT_COMMIT_TYPES,
      ),
    ).toBe("➕ add login\n🩹 crash\n📃 notes\nplain detail");
  });
});

describe("migrateCommitTypes", () => {
  it("replaces the previous default list", () => {
    const previous = [
      { name: "feat", prefix: "➕" },
      { name: "fix", prefix: "🛠️" },
      { name: "docs", prefix: "📝" },
      { name: "style", prefix: "💄" },
      { name: "refactor", prefix: "♻️" },
      { name: "test", prefix: "✅" },
      { name: "chore", prefix: "🔧" },
    ];
    expect(migrateCommitTypes(previous)).toEqual(DEFAULT_COMMIT_TYPES);
  });

  it("adds chore to the default list from before it was added", () => {
    const previous = DEFAULT_COMMIT_TYPES.filter((item) => item.name !== "chore");
    expect(migrateCommitTypes(previous)).toEqual(DEFAULT_COMMIT_TYPES);
  });

  it("keeps a user-customized list", () => {
    const custom = [{ name: "feat", prefix: "⭐" }];
    expect(migrateCommitTypes(custom)).toEqual(custom);
  });
});
