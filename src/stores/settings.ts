import { isTauri } from "@tauri-apps/api/core";
import { defineStore } from "pinia";
import { computed, reactive, ref, toRaw, watch } from "vue";
import { detectLocale, i18n, type Locale } from "@/i18n";
import { api } from "@/lib/api";
import { applyTheme, builtinThemes, findTheme, type Theme } from "@/themes";
import { useToastStore } from "./toasts";

export interface Settings {
  locale: Locale | "auto";
  theme: string;
  customThemes: Theme[];
  /** Colours changed on top of the current theme. */
  colors: { background?: string; foreground?: string; cursor?: string; text?: string; accent?: string };
  fontFamily: string;
  fontSize: number;
  lineHeight: number;
  cursorStyle: "block" | "bar" | "underline";
  cursorBlink: boolean;
  scrollback: number;
  /** Automatic retries after transport loss; never for a login rejection. */
  reconnectAttempts: number;
  copyOnSelect: boolean;
  rightClickPaste: boolean;
  confirmPaste: boolean;
  showHidden: boolean;
  /** Minutes without input before the vault locks; 0 never locks. */
  autoLock: number;
  autoCheckUpdates: boolean;
  autoDownloadUpdates: boolean;
}

export const defaults: Settings = {
  locale: "auto", theme: "aurora", customThemes: [], colors: {}, fontFamily: "", fontSize: 14, lineHeight: 1.2,
  cursorStyle: "block", cursorBlink: true, scrollback: 10_000, copyOnSelect: false, rightClickPaste: true,
  reconnectAttempts: 5, confirmPaste: true, showHidden: false, autoLock: 0,
  autoCheckUpdates: true, autoDownloadUpdates: true,
};
const FALLBACK_FONTS = '"JetBrains Mono", "Cascadia Code", "SF Mono", Menlo, Consolas, "Noto Sans Mono CJK SC", "PingFang SC", "Microsoft YaHei UI", monospace';

export const useSettingsStore = defineStore("settings", () => {
  const values = reactive<Settings>(structuredClone(defaults));
  const saved = ref(0);
  let loading = false;

  const themes = computed(() => [...builtinThemes, ...values.customThemes]);
  const theme = computed<Theme>(() => {
    const base = findTheme(values.theme, values.customThemes);
    const { background, foreground, cursor, text, accent } = values.colors;
    const clean = <T extends object>(o: T) => Object.fromEntries(Object.entries(o).filter(([, v]) => v)) as Partial<T>;
    return {
      ...base,
      ui: { ...base.ui, ...clean({ text, accent }) } as Theme["ui"],
      terminal: { ...base.terminal, ...clean({ background, foreground, cursor }) } as Theme["terminal"],
    };
  });
  const font = computed(() => (values.fontFamily ? `"${values.fontFamily.replace(/["\\;]/g, "")}", ${FALLBACK_FONTS}` : FALLBACK_FONTS));

  watch(theme, (value) => applyTheme(value), { immediate: true });
  watch(() => values.locale, (locale) => {
    i18n.global.locale.value = locale === "auto" ? detectLocale() : locale;
    document.documentElement.lang = i18n.global.locale.value;
  }, { immediate: true });

  /** Also called after a sync, because settings may have arrived with it. */
  async function load() {
    if (!isTauri()) return;
    const stored = await api.settings();
    loading = true;
    Object.assign(values, structuredClone(defaults), stored ?? {});
    // Watchers run before the next tick and must still see `loading`.
    await Promise.resolve();
    loading = false;
  }

  let timer: ReturnType<typeof setTimeout> | undefined;
  watch(values, () => {
    if (loading || !isTauri()) return;
    clearTimeout(timer);
    timer = setTimeout(async () => {
      try {
        await api.saveSettings(structuredClone(toRaw(values)) as unknown as Record<string, unknown>);
        saved.value++;
      } catch (error) {
        useToastStore().error(error);
      }
    }, 500);
  }, { deep: true, flush: "sync" });

  return { values, themes, theme, font, saved, load };
});
