import { describe, expect, it } from "vitest";
import { DEFAULT_COMMIT_TYPES, withCommitPrefix } from "./commitFormat";

const feat = DEFAULT_COMMIT_TYPES[0];
const fix = DEFAULT_COMMIT_TYPES[1];

describe("withCommitPrefix", () => {
  it("inserts a prefix into an empty message", () => {
    expect(withCommitPrefix("", feat, DEFAULT_COMMIT_TYPES)).toBe("➕ ");
  });

  it("replaces a conventional type prefix", () => {
    expect(withCommitPrefix("feat: add login", fix, DEFAULT_COMMIT_TYPES)).toBe(
      "🛠️ add login",
    );
  });

  it("replaces another configured prefix", () => {
    expect(withCommitPrefix("➕ add login", fix, DEFAULT_COMMIT_TYPES)).toBe(
      "🛠️ add login",
    );
  });

  it("keeps the body and unrelated first lines", () => {
    expect(withCommitPrefix("plain subject\n\n- detail", feat, DEFAULT_COMMIT_TYPES)).toBe(
      "➕ plain subject\n\n- detail",
    );
  });
});
