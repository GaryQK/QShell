import { expect, it } from "vitest";
import { clipLog, LOG_CAPACITY, filterLogs, HIGHLIGHT_LIMIT, levelOf, logDecoder, taggedLines } from "./dockerLogs";

it("distinguishes explicit severities from message content and keeps other lines in All", () => {
  expect(levelOf('{"level":"INFO","message":"error count 0"}')).toBe("info");
  expect(levelOf("[WARNING] connection slow")).toBe("warn");
  expect(levelOf("2026-12-25T09:00:00Z severity=FATAL service stopped")).toBe("error");
  expect(levelOf("trace request")).toBe("debug");
  expect(levelOf("information about errors")).toBeUndefined();
  expect(filterLogs("a\n\nb\n", "", "all", false)).toMatchObject({ shown:3, total:3, text:"a\n\nb\n" });
});
it("matches literal metacharacters, counts all occurrences and bounds only the highlights", () => {
  const text = "INFO [a]+\nERROR [A]+ [a]+\nERROR aaa\n";
  const result = filterLogs(text,"[a]+","error",false);
  expect(result).toMatchObject({ shown:1, total:3, hits:2, text:"ERROR [A]+ [a]+\n" });
  expect(result.parts.join("")).toBe(result.text);
  expect(filterLogs(text,"[a]+","error",true).hits).toBe(1);
  const many = "X".repeat(HIGHLIGHT_LIMIT + 5);
  const highlighted = filterLogs(many,"x","all",false);
  expect(highlighted.parts).toHaveLength(2 * HIGHLIGHT_LIMIT + 1);
  expect(highlighted.hits).toBe(many.length);
  expect(highlighted.parts.join("")).toBe(many);
});
it("keeps full lines and never leaves a lone surrogate at the rolling buffer boundary", () => {
  const suffix = "a".repeat(LOG_CAPACITY - 1);
  expect(clipLog("🟡" + suffix)).toBe(suffix);
  expect(clipLog("old line\n" + suffix)).toBe(suffix);
  expect(clipLog("abc\ndef")).toBe("abc\ndef");
});
it("retains split UTF-8 and removes split ANSI colours", () => {
  const decode = logDecoder();
  const bytes = new TextEncoder().encode("\x1b[31m故障\x1b[0m\n");
  expect(Array.from(bytes,b => decode(new Uint8Array([b]))).join("") + decode()).toBe("故障\n");
});

it("orders complete lines by arrival without allowing one stream to finish another's line", () => {
  const worker = taggedLines("error-worker"), api = taggedLines("api");
  const text = worker("INFO par").output + api("WARN x\n\nlast").output + worker("tial\n").output + api("", true).output;
  expect(text).toBe("[api] WARN x\n[api] \n[error-worker] INFO partial\n[api] last\n");
  expect(filterLogs(text, "", "error", false, "").shown).toBe(0);
  expect(filterLogs(text, "", "info", false, "error-worker").text).toBe("[error-worker] INFO partial\n");
  expect(filterLogs(text, "", "all", false, "api").shown).toBe(3);
  expect(api("", true).output).toBe("");
});
it("bounds an unterminated line without losing its tag or splitting a surrogate pair", () => {
  const tag = taggedLines("a");
  const suffix = "x".repeat(LOG_CAPACITY - 6);
  expect(tag("old🟡" + suffix)).toEqual({output:"", clipped:true});
  expect(tag("\n").output).toBe("[a] " + suffix + "\n");
});
