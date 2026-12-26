import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { defineStore } from "pinia";
import { ref, watch } from "vue";

export type ViewId = "terminal" | "files" | "ops" | "docker" | "sync";

export interface AppInfo {
  version: string;
  os: string;
  arch: string;
  mobile: boolean;
}

export const useUiStore = defineStore("ui", () => {
  const view = ref<ViewId>("terminal");
  const hostsOpen = ref(localStorage.getItem("qshell.hostsOpen") !== "false");
  const metricsOpen = ref(localStorage.getItem("qshell.metricsOpen") !== "false");
  watch(hostsOpen, v => localStorage.setItem("qshell.hostsOpen",String(v)));
  watch(metricsOpen, v => localStorage.setItem("qshell.metricsOpen",String(v)));
  const jobs = ref(0);
  const dirtyEditors = ref(0);
  const shortcutsOpen = ref(false);
  const showBoard = ref(false);
  const diagnoseTarget = ref("");
  const processLink = ref<{ target: string; pid: number } | null>(null);
  const paletteOpen = ref(false);
  const settingsOpen = ref(false);
  const vaultOpen = ref(false);
  const info = ref<AppInfo>({ version: "0.1.0", os: "web", arch: "", mobile: false });

  /** The on-screen keyboard shrinks the page a lot; rotating changes the width too. */
  const keyboardOpen = ref(false);
  let fullHeight = window.innerHeight;
  let width = window.innerWidth;
  window.addEventListener("resize", () => {
    if (window.innerWidth !== width) fullHeight = window.innerHeight;
    width = window.innerWidth;
    fullHeight = Math.max(fullHeight, window.innerHeight);
    keyboardOpen.value = info.value.mobile && window.innerHeight < fullHeight * 0.8;
  });

  /**
   * Minimized or in the tray. The web view does not notice either, so
   * `document.hidden` stays false. Use this to skip work nobody can see.
   */
  const hidden = ref(false);
  async function watchWindow() {
    const window = getCurrentWindow();
    const update = async () => {
      const [minimized, visible] = await Promise.all([window.isMinimized(), window.isVisible()]);
      hidden.value = minimized || !visible;
    };
    await Promise.all([window.onResized(update), window.onFocusChanged(update), listen("window:visibility", update)]);
    // Someone using the page can see it, however the window was brought back.
    for (const event of ["pointermove", "keydown", "focus"]) {
      document.defaultView?.addEventListener(event, () => { if (hidden.value) void update(); }, { capture: true, passive: true });
    }
  }

  async function loadInfo() {
    if (!isTauri()) return;
    info.value = await invoke<AppInfo>("app_info");
    if (!info.value.mobile) await watchWindow().catch(() => {});
  }

  return { showBoard, diagnoseTarget, jobs, dirtyEditors, view, shortcutsOpen, processLink, hostsOpen, metricsOpen, paletteOpen, settingsOpen, vaultOpen, keyboardOpen, hidden, info, loadInfo };
});
