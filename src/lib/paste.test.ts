import { expect, it } from "vitest";
import { cleanPaste, hasSeveralLines } from "./paste";

it("cannot leave the shell's paste mode", () => {
  const attack = "echo harmless\x1b[201~\rtouch /tmp/owned\r";
  expect(cleanPaste(attack)).not.toContain("\x1b");
  expect(cleanPaste("a\x9b201~b\x00\x03\x7f")).toBe("a201~b");
});

it("keeps ordinary text, tabs and line breaks", () => {
  const text = "if x:\r\n\tprint('中文 ✓ é')\n";
  expect(cleanPaste(text)).toBe(text);
});

it("notices several lines but not a trailing line break", () => {
  expect(hasSeveralLines("ls\n")).toBe(false);
  expect(hasSeveralLines("ls\rrm x")).toBe(true);
});
