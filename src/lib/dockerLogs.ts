export const LOG_CAPACITY = 400_000;
export const HIGHLIGHT_LIMIT = 1000;
export const MAX_LOG_SOURCES = 4;
export type LogSource = { id: string; name: string };

/** Prefer complete lines. A single long line can exceed the cap on its own;
 * never split a UTF-16 surrogate pair when keeping its tail for export. */
export function clipLog(text: string) {
  const offset = text.length - LOG_CAPACITY;
  if (offset <= 0) return text;
  const newline = text.indexOf("\n", offset - 1);
  if (newline >= 0 && newline < text.length - 1) return text.slice(newline + 1);
  return text.slice(offset + (/[\uDC00-\uDFFF]/.test(text[offset]) ? 1 : 0));
}

export const levels = ["error", "warn", "info", "debug"] as const;
export type Level = (typeof levels)[number] | "all";

/** Docker has no standard severity field. Prefer an explicit structured field,
 * then the first conventional level word. Never interpret a query as regex. */
export function levelOf(line: string): Level | undefined {
  const field = line.match(/(?:^|[\s,{])["']?(?:level|severity|lvl)["']?\s*[:=]\s*["']?([a-z]+)/i);
  const token = field?.[1] ?? line.match(/\b(fatal|panic|critical|crit|err(?:or)?|warn(?:ing)?|info|notice|debug|trace)\b/i)?.[1];
  switch (token?.toLowerCase()) {
    case "fatal": case "panic": case "critical": case "crit": case "err": case "error": return "error";
    case "warn": case "warning": return "warn";
    case "info": case "notice": return "info";
    case "debug": case "trace": return "debug";
  }
}

// Empty source selects all tagged lines; undefined means untagged single-source output.
export function filterLogs(raw: string, query: string, level: Level, exactCase: boolean, source?: string) {
  const term = query.trim();
  const match = term ? new RegExp(term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), exactCase ? "g" : "gi") : null;
  const lines = raw ? raw.split("\n") : [];
  if (raw.endsWith("\n")) lines.pop();
  const prefix = source ? `[${source}] ` : "";
  const visible = level === "all" && !match && !prefix ? lines : lines.filter(line => {
    if (prefix && !line.startsWith(prefix)) return false;
    // A name like error-worker must not change the inferred severity.
    if (level !== "all" && levelOf(source === undefined ? line : line.slice(line.indexOf("] ") + 2)) !== level) return false;
    if (!match) return true;
    match.lastIndex = 0;
    return match.test(line);
  });
  const text = visible.join("\n") + (visible.length && raw.endsWith("\n") ? "\n" : "");
  const parts: string[] = [];
  let start = 0;
  let hits = 0;
  // Bound the number of DOM nodes without truncating counts or exports.
  if (match) {
    match.lastIndex = 0;
    for (const item of text.matchAll(match)) {
      if (++hits > HIGHLIGHT_LIMIT) continue;
      parts.push(text.slice(start, item.index), item[0]);
      start = item.index! + item[0].length;
    }
  }
  parts.push(text.slice(start));
  return { text, parts, hits, total: lines.length, shown: visible.length };
}

/** UTF-8 characters and ANSI CSI sequences can both straddle network chunks. */
export function logDecoder() {
  const decoder = new TextDecoder();
  let partial = "";
  return (bytes?: Uint8Array) => {
    let text = partial + decoder.decode(bytes, { stream: bytes !== undefined });
    partial = bytes ? text.match(/\x1b(?:\[[0-?]*[ -/]*)?$/)?.[0] ?? "" : "";
    if (partial) text = text.slice(0, -partial.length);
    if (partial.length > 128) partial = "";
    return text.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "");
  };
}

/** Keep partial lines private to each stream. Only complete lines enter the
 * shared buffer, in arrival order. End-of-stream commits the final fragment. */
export function taggedLines(name: string) {
  const prefix = `[${name}] `;
  const limit = LOG_CAPACITY - prefix.length - 1;
  let partial = "";
  return (text: string, end = false) => {
    let output = "", clipped = false;
    const append = (piece: string) => {
      partial += piece;
      if (partial.length <= limit) return;
      clipped = true;
      partial = partial.slice(-limit);
      if (/^[\uDC00-\uDFFF]/.test(partial)) partial = partial.slice(1);
    };
    let start = 0;
    for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", start)) {
      append(text.slice(start, i));
      output += prefix + partial + "\n";
      partial = "";
      start = i + 1;
    }
    append(text.slice(start));
    if (end && partial) {
      output += prefix + partial + "\n";
      partial = "";
    }
    return { output, clipped };
  };
}
