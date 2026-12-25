import { onBeforeUnmount, onMounted } from "vue";
import { api } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useSessionStore } from "@/stores/sessions";
import { defaults, useSettingsStore } from "@/stores/settings";
import { useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

/** Capture before xterm, but never consume plain shell control keys or editor bindings. */
export function useWorkspaceKeys(newHost: () => void, toggleBuffer: () => void) {
  const ui = useUiStore();
  const data = useDataStore();
  const sessions = useSessionStore();
  const settings = useSettingsStore();
  const toasts = useToastStore();
  let ctrlAt = 0;
  function onKey(event: KeyboardEvent) {
    if (!data.vault?.unlocked || event.isComposing || event.defaultPrevented) return;
    const { code, shiftKey: shift, altKey: alt, ctrlKey: ctrl, metaKey: meta } = event;
    const mod = (ctrl || meta) && !alt;
    const inTerm = event.target instanceof Element && !!event.target.closest(".xterm");
    const palette = mod && ((shift && code === "KeyP") || (code === "KeyK" && (shift || !inTerm)));
    const help = (!alt && !shift && !ctrl && !meta && code === "F1") || (mod && !shift && !inTerm && code === "Slash");
    // While a dialog owns focus, allow only its own toggle. In particular,
    // a close-tab shortcut must not reach the workspace behind the dialog.
    const modal = document.querySelector('[role="dialog"][data-state="open"]');
    if (document.querySelector('[role="menu"]')) return;
    if (modal && !(ui.paletteOpen && palette) && !(ui.shortcutsOpen && help)) return;
    const terminal = ui.view === "terminal";
    let run: (() => unknown) | undefined;
    if (code === "ControlLeft" || code === "ControlRight") {
      if (event.repeat || !terminal || !sessions.active || shift || alt || meta) return;
      const now = Date.now();
      if (now - ctrlAt < 350) { toggleBuffer(); ctrlAt = 0; }
      else ctrlAt = now;
      return;
    }
    // A different key turns the first Ctrl into a chord, not a double tap.
    ctrlAt = 0;
    if (palette) run = () => ui.paletteOpen = !ui.paletteOpen;
    else if (help) run = () => ui.shortcutsOpen = !ui.shortcutsOpen;
    else if (ctrl && !alt && !meta && code === "Tab") run = () => {
      ui.view = "terminal";
      sessions.cycle(shift ? -1 : 1);
    };
    else if (alt && !ctrl && !meta && !shift && /^Digit[0-9]$/.test(code)) run = () => {
      const index = Number(code.slice(-1));
      const tab = sessions.tabs[index - 1];
      if (index && !tab) return;
      ui.view = "terminal";
      sessions.tabId = tab?.id ?? null;
    };
    else if (mod && !shift && code === "Comma") run = () => ui.settingsOpen = true;
    else if (mod && shift && code === "KeyN") run = () => { ui.view = "terminal"; newHost(); };
    else if (mod && shift && code === "KeyL" && data.vault.mode === "password") run = () => {
      void api.vaultLock().then(data.applyVault).catch(toasts.error);
    };
    else if (terminal && sessions.active) {
      if (mod && shift && code === "KeyT") run = sessions.duplicate;
      if (mod && shift && code === "KeyW") run = () => sessions.closeTab(sessions.tabId!);
      if (mod && shift && code === "KeyE") run = sessions.toggleFiles;
      if (alt && !ctrl && !meta && !shift && code === "KeyB") run = toggleBuffer;
      if (mod && ["Equal", "Minus", "Digit0", "NumpadAdd", "NumpadSubtract", "Numpad0"].includes(code)) {
        run = () => {
          const delta = code === "Equal" || code === "NumpadAdd" ? 1 : -1;
          settings.values.fontSize = code.endsWith("0") ? defaults.fontSize : Math.min(28, Math.max(9, settings.values.fontSize + delta));
        };
      }
    }
    if (!run) return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat || code === "Tab" || code === "Equal" || code === "Minus") run();
  }
  onMounted(() => window.addEventListener("keydown", onKey, true));
  onBeforeUnmount(() => window.removeEventListener("keydown", onKey, true));
}
