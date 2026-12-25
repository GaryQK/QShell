import type { TerminalPalette, Theme } from "@/themes";

const ANSI = [
  "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
  "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite",
] as const;

const HEX = /^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i;

function hex(value: unknown): string | undefined {
  if (typeof value !== "string" || !HEX.test(value.trim())) return undefined;
  const v = value.trim().toLowerCase();
  return v.length === 4 ? `#${v[1]}${v[1]}${v[2]}${v[2]}${v[3]}${v[3]}` : v.slice(0, 7);
}

function channels(color: string): [number, number, number] {
  return [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16)) as [number, number, number];
}

/** Moves `from` towards `to` by `amount`, between 0 and 1. */
export function mix(from: string, to: string, amount: number): string {
  const [a, b] = [channels(from), channels(to)];
  return `#${a.map((v, i) => Math.round(v + (b[i]! - v) * amount).toString(16).padStart(2, "0")).join("")}`;
}

export function isDark(color: string): boolean {
  const [r, g, b] = channels(color);
  return 0.299 * r + 0.587 * g + 0.114 * b < 128;
}

/** Derives interface colours from a terminal palette. */
function build(name: string, colors: Partial<TerminalPalette>): Theme {
  const { background, foreground } = colors;
  const missing = ANSI.filter((key) => !colors[key]);
  if (!background || !foreground || missing.length) throw new Error("incomplete theme");
  const dark = isDark(background);
  const terminal = {
    cursor: foreground,
    selectionBackground: mix(background, foreground, 0.25),
    ...colors,
  } as TerminalPalette;
  const accent = dark ? terminal.brightBlue : terminal.blue;
  return {
    id: `custom-${crypto.randomUUID()}`,
    name,
    dark,
    ui: {
      base: mix(background, "#000000", dark ? 0.18 : 0.06),
      surface: mix(background, "#000000", dark ? 0.06 : 0.02),
      raised: mix(background, "#ffffff", dark ? 0.07 : 0.5),
      text: foreground,
      muted: mix(foreground, background, 0.4),
      accent,
      accentAlt: dark ? terminal.brightMagenta : terminal.magenta,
      onAccent: isDark(accent) ? "#ffffff" : "#0b0f17",
    },
    terminal,
  };
}

/** VS Code themes are JSON with comments and trailing commas. */
function parseJsonc(text: string): Record<string, unknown> {
  const clean = text.replace(/("(?:\\.|[^"\\])*")|\/\/[^\n]*|\/\*[\s\S]*?\*\//g, (_, string: string) => string ?? "");
  return JSON.parse(clean.replace(/("(?:\\.|[^"\\])*")|,(?=\s*[}\]])/g, (_, string: string) => string ?? ""));
}

function fromIterm(text: string, name: string): Theme {
  const xml = new DOMParser().parseFromString(text, "text/xml");
  const read = (node: Element) => {
    const values: Record<string, number> = {};
    for (const key of node.querySelectorAll(":scope > key")) values[key.textContent!] = Number(key.nextElementSibling?.textContent);
    return `#${["Red", "Green", "Blue"].map((c) => Math.round((values[`${c} Component`] ?? 0) * 255).toString(16).padStart(2, "0")).join("")}`;
  };
  const colors: Partial<TerminalPalette> = {};
  for (const key of xml.querySelectorAll("plist > dict > key")) {
    const node = key.nextElementSibling;
    if (!node) continue;
    const label = key.textContent!;
    const ansi = /^Ansi (\d+) Color$/.exec(label);
    if (ansi && ANSI[Number(ansi[1])]) colors[ANSI[Number(ansi[1])]!] = read(node);
    else if (label === "Background Color") colors.background = read(node);
    else if (label === "Foreground Color") colors.foreground = read(node);
    else if (label === "Cursor Color") colors.cursor = read(node);
    else if (label === "Selection Color") colors.selectionBackground = read(node);
  }
  return build(name, colors);
}

/** Reads QShell, Windows Terminal, VS Code and iTerm2 themes. */
export function importTheme(text: string, fileName: string): Theme {
  const name = fileName.replace(/\.[^.]+$/, "");
  if (text.trimStart().startsWith("<")) return fromIterm(text, name);
  const json = parseJsonc(text);

  if (json.format === "qshell-theme") {
    const theme = json.theme as Theme;
    // Rebuild from checked colours: the values end up in style properties.
    const colors = Object.fromEntries(Object.entries(theme.terminal).map(([k, v]) => [k, hex(v)]));
    const built = build(String(theme.name).slice(0, 60), colors);
    for (const key of Object.keys(built.ui) as (keyof Theme["ui"])[]) built.ui[key] = hex(theme.ui?.[key]) ?? built.ui[key];
    return built;
  }

  const source = (json.colors ?? json) as Record<string, unknown>;
  const isCode = "terminal.ansiBlack" in source;
  const cap = (key: string) => key[0]!.toUpperCase() + key.slice(1);
  const colors: Partial<TerminalPalette> = {};
  for (const key of ANSI) {
    // Windows Terminal calls magenta "purple".
    const other = key.replace("magenta", "purple").replace("Magenta", "Purple");
    colors[key] = hex(isCode ? source[`terminal.ansi${cap(key)}`] : (source[key] ?? source[other]));
  }
  colors.background = hex(isCode ? (source["terminal.background"] ?? source["editor.background"]) : source.background);
  colors.foreground = hex(isCode ? (source["terminal.foreground"] ?? source["editor.foreground"] ?? source.foreground) : source.foreground);
  const cursor = hex(isCode ? source["terminalCursor.foreground"] : source.cursorColor);
  const selection = hex(isCode ? source["terminal.selectionBackground"] : source.selectionBackground);
  if (cursor) colors.cursor = cursor;
  if (selection) colors.selectionBackground = selection;
  return build(typeof json.name === "string" ? json.name.slice(0, 60) : name, colors);
}

export function exportTheme(theme: Theme): string {
  return JSON.stringify({ format: "qshell-theme", theme }, null, 2);
}
