import { system } from "@/lib/system";

export interface TerminalPalette {
  background: string;
  foreground: string;
  cursor: string;
  selectionBackground: string;
  black: string;
  red: string;
  green: string;
  yellow: string;
  blue: string;
  magenta: string;
  cyan: string;
  white: string;
  brightBlack: string;
  brightRed: string;
  brightGreen: string;
  brightYellow: string;
  brightBlue: string;
  brightMagenta: string;
  brightCyan: string;
  brightWhite: string;
}

export interface UiPalette {
  /** App backdrop, the lowest layer. */
  base: string;
  /** Side panels and bars. */
  surface: string;
  /** Cards, inputs and popovers. */
  raised: string;
  text: string;
  muted: string;
  accent: string;
  accentAlt: string;
  /** Text drawn on top of the accent colour. */
  onAccent: string;
}

export interface Theme {
  id: string;
  name: string;
  dark: boolean;
  ui: UiPalette;
  terminal: TerminalPalette;
}

type Ansi = [string, string, string, string, string, string, string, string];

function terminal(
  background: string,
  foreground: string,
  cursor: string,
  selectionBackground: string,
  n: Ansi,
  b: Ansi,
): TerminalPalette {
  return {
    background, foreground, cursor, selectionBackground,
    black: n[0], red: n[1], green: n[2], yellow: n[3],
    blue: n[4], magenta: n[5], cyan: n[6], white: n[7],
    brightBlack: b[0], brightRed: b[1], brightGreen: b[2], brightYellow: b[3],
    brightBlue: b[4], brightMagenta: b[5], brightCyan: b[6], brightWhite: b[7],
  };
}

export const builtinThemes: Theme[] = [
  {
    id: "aurora",
    name: "Aurora",
    dark: true,
    ui: { base: "#0b0f17", surface: "#101622", raised: "#172030", text: "#e6edf7", muted: "#8593ab", accent: "#5eead4", accentAlt: "#60a5fa", onAccent: "#06201c" },
    terminal: terminal("#0b0f17", "#dce5f3", "#5eead4", "#2a3b57",
      ["#1c2536", "#f87171", "#4ade80", "#fbbf24", "#60a5fa", "#a78bfa", "#5eead4", "#cbd5e1"],
      ["#64748b", "#fca5a5", "#86efac", "#fcd34d", "#93c5fd", "#c4b5fd", "#99f6e4", "#f8fafc"]),
  },
  {
    id: "tokyo-night",
    name: "Tokyo Night",
    dark: true,
    ui: { base: "#16161e", surface: "#1a1b26", raised: "#24283b", text: "#c0caf5", muted: "#7f88b0", accent: "#7aa2f7", accentAlt: "#bb9af7", onAccent: "#0f1220" },
    terminal: terminal("#1a1b26", "#c0caf5", "#c0caf5", "#33467c",
      ["#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#a9b1d6"],
      ["#565f89", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5"]),
  },
  {
    id: "dracula",
    name: "Dracula",
    dark: true,
    ui: { base: "#1e1f29", surface: "#252733", raised: "#303341", text: "#f8f8f2", muted: "#949cc0", accent: "#bd93f9", accentAlt: "#ff79c6", onAccent: "#1b1428" },
    terminal: terminal("#282a36", "#f8f8f2", "#ff79c6", "#44475a",
      ["#21222c", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2"],
      ["#6272a4", "#ff6e6e", "#69ff94", "#ffffa5", "#d6acff", "#ff92df", "#a4ffff", "#ffffff"]),
  },
  {
    id: "nord",
    name: "Nord",
    dark: true,
    ui: { base: "#272c36", surface: "#2e3440", raised: "#3b4252", text: "#eceff4", muted: "#a3aec2", accent: "#88c0d0", accentAlt: "#81a1c1", onAccent: "#1d2a30" },
    terminal: terminal("#2e3440", "#d8dee9", "#d8dee9", "#4c566a",
      ["#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0", "#e5e9f0"],
      ["#4c566a", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#8fbcbb", "#eceff4"]),
  },
  {
    id: "ember",
    name: "Ember",
    dark: true,
    ui: { base: "#191616", surface: "#211d1d", raised: "#2e2827", text: "#f7efe9", muted: "#a89a92", accent: "#ffb277", accentAlt: "#ff7a90", onAccent: "#2b1607" },
    terminal: terminal("#1c1818", "#f3e9e2", "#ffb277", "#4a3a35",
      ["#2e2827", "#ff7a90", "#a9dc76", "#ffd866", "#7ab8f5", "#c9a3f5", "#78dce8", "#e9ddd5"],
      ["#7d706a", "#ff9aab", "#c0e89a", "#ffe28f", "#9dcbf8", "#d9bdf8", "#a0e7ef", "#fffaf6"]),
  },
  {
    id: "paper",
    name: "Paper",
    dark: false,
    ui: { base: "#e9e2d2", surface: "#f1ebdd", raised: "#faf6ec", text: "#3a3428", muted: "#786e5b", accent: "#2f6f5e", accentAlt: "#9a5b13", onAccent: "#ffffff" },
    terminal: terminal("#f7f2e6", "#3a3428", "#2f6f5e", "#d9cfb8",
      ["#3a3428", "#b3261e", "#2e7d32", "#8a5a00", "#1f5fa8", "#7b3fa0", "#0f766e", "#8b806b"],
      ["#6b6250", "#c9372c", "#388e3c", "#a16a00", "#2f74c4", "#9152b8", "#14857b", "#3a3428"]),
  },
  {
    id: "daylight",
    name: "Daylight",
    dark: false,
    ui: { base: "#eef2f7", surface: "#f8fafc", raised: "#ffffff", text: "#172033", muted: "#5d6b82", accent: "#2563eb", accentAlt: "#7c3aed", onAccent: "#ffffff" },
    terminal: terminal("#ffffff", "#172033", "#2563eb", "#cfe0ff",
      ["#172033", "#c81e1e", "#15803d", "#a15c07", "#1d4ed8", "#7e22ce", "#0e7490", "#64748b"],
      ["#475569", "#dc2626", "#16a34a", "#b45309", "#2563eb", "#9333ea", "#0891b2", "#0f172a"]),
  },
];

export function findTheme(id: string, custom: Theme[] = []): Theme {
  return [...custom, ...builtinThemes].find((t) => t.id === id) ?? builtinThemes[0]!;
}

export function applyTheme(theme: Theme, root: HTMLElement = document.documentElement): void {
  const { ui, terminal: term } = theme;
  const vars: Record<string, string> = {
    "--q-base": ui.base,
    "--q-surface": ui.surface,
    "--q-raised": ui.raised,
    "--q-text": ui.text,
    "--q-muted": ui.muted,
    "--q-accent": ui.accent,
    "--q-accent-alt": ui.accentAlt,
    "--q-on-accent": ui.onAccent,
    "--q-success": term.green,
    "--q-warning": term.yellow,
    "--q-danger": term.red,
    "--q-terminal": term.background,
  };
  for (const [key, value] of Object.entries(vars)) root.style.setProperty(key, value);
  root.style.colorScheme = theme.dark ? "dark" : "light";
  root.dataset.theme = theme.id;
  system?.setDark(theme.dark);
}
