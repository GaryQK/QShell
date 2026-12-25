import { describe, expect, it } from "vitest";
import { formatBytes, formatMode, parentPath, shellQuote } from "./format";

describe("format", () => {
  it("formats sizes", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1023)).toBe("1023 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(5 * 1024 ** 3)).toBe("5.0 GB");
  });

  it("formats permissions", () => {
    expect(formatMode(0o755)).toBe("rwxr-xr-x");
    expect(formatMode(0o1777)).toBe("rwxrwxrwt");
    expect(formatMode(0o4644)).toBe("rwSr--r--");
  });

  it("quotes for the shell", () => {
    expect(shellQuote("it's $HOME")).toBe("'it'\\''s $HOME'");
  });

  it("finds the parent folder", () => {
    expect(parentPath("/a/b/")).toBe("/a");
    expect(parentPath("/a")).toBe("/");
    expect(parentPath("/")).toBe("/");
  });
});
