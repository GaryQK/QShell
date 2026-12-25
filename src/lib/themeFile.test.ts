// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import { builtinThemes } from "@/themes";
import { exportTheme, importTheme } from "./themeFile";

const names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
const cap = (s: string) => s[0]!.toUpperCase() + s.slice(1);

describe("theme files", () => {
  it("round-trips its own format", () => {
    const theme = builtinThemes[1]!;
    const back = importTheme(exportTheme(theme), "x.json");
    expect(back).toMatchObject({ name: theme.name, dark: theme.dark, ui: theme.ui, terminal: theme.terminal });
  });

  it("reads Windows Terminal schemes", () => {
    const scheme: Record<string, string> = { name: "WT", background: "#0C0C0C", foreground: "#CCC" };
    for (const n of names) {
      const key = n === "magenta" ? "purple" : n;
      scheme[key] = "#112233";
      scheme[`bright${cap(key)}`] = "#445566";
    }
    const theme = importTheme(JSON.stringify(scheme), "x.json");
    expect(theme).toMatchObject({ name: "WT", dark: true });
    expect(theme.terminal).toMatchObject({ foreground: "#cccccc", magenta: "#112233", brightMagenta: "#445566" });
  });

  it("reads VS Code themes with comments", () => {
    const lines = names.flatMap((n) => [`"terminal.ansi${cap(n)}": "#112233",`, `"terminal.ansiBright${cap(n)}": "#445566ff",`]);
    const text = `{ // comment\n "name": "Code // not a comment", "colors": { "editor.background": "#ffffff", "editor.foreground": "#000000", ${lines.join("\n")} } }`;
    const theme = importTheme(text, "x.json");
    expect(theme).toMatchObject({ name: "Code // not a comment", dark: false });
    expect(theme.terminal.brightRed).toBe("#445566");
  });

  it("reads iTerm2 colours", () => {
    const color = "<dict><key>Red Component</key><real>1</real><key>Green Component</key><real>0.5</real><key>Blue Component</key><real>0</real></dict>";
    const keys = [...Array.from({ length: 16 }, (_, i) => `Ansi ${i} Color`), "Background Color", "Foreground Color"];
    const xml = `<?xml version="1.0"?><plist version="1.0"><dict>${keys.map((k) => `<key>${k}</key>${color}`).join("")}</dict></plist>`;
    expect(importTheme(xml, "Mine.itermcolors")).toMatchObject({ name: "Mine", terminal: { red: "#ff8000" } });
  });

  it("rejects incomplete or unsafe files", () => {
    expect(() => importTheme("{}", "x.json")).toThrow();
    const bad = JSON.parse(exportTheme(builtinThemes[0]!));
    bad.theme.terminal.red = "url(https://example.com)";
    expect(() => importTheme(JSON.stringify(bad), "x.json")).toThrow();
  });
});
