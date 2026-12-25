import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";
import { i18n } from "@/i18n";
import { api, type AppUpdate, type UpdateProgress } from "@/lib/api";
import { useDataStore } from "./data";
import { useSettingsStore } from "./settings";
import { useToastStore } from "./toasts";
import { useUiStore } from "./ui";

const DAY = 24 * 60 * 60 * 1000;
// available includes manual-only releases. Only a verified native download
// can enter ready; progress reaching 100% is not proof of verification.
type Phase = "idle" | "checking" | "latest" | "available" | "downloading" | "ready" | "installing";

export const useUpdateStore = defineStore("updates", () => {
  const ui = useUiStore();
  const settings = useSettingsStore();
  const data = useDataStore();
  const guardClose = ref(false);
  const confirmQuit = ref(false);
  const requested = ref(false);
  // Consent to install on exit is local to this device, never synced.
  const installOnExit = ref(localStorage.getItem("qshell.installOnExit") === "true");
  watch(installOnExit, enabled => localStorage.setItem("qshell.installOnExit", String(enabled)));
  const phase = ref<Phase>("idle");
  const available = ref<AppUpdate | null>(null);
  const checkedAt = ref(0);
  const progress = ref<UpdateProgress>({ downloaded: 0, total: null });
  const error = ref("");
  const busy = computed(() => ["checking", "downloading", "installing"].includes(phase.value));
  let timer: ReturnType<typeof setTimeout> | undefined;
  // Unlike checkedAt, this includes failed attempts and only lasts for this run.
  let lastAttempt = 0;

  function open() {
    requested.value = true;
    ui.settingsOpen = true;
  }

  function failure(reason: unknown) {
    const key = typeof reason === "string" ? reason : "unknown";
    error.value = i18n.global.te(`updates.${key}`) ? key : "unknown";
  }

  async function check(automatic = false) {
    // Preserve ready: a successful native check replaces the package and its bytes.
    if (busy.value || phase.value === "ready") return;
    if (!isTauri()) {
      error.value = "web";
      return;
    }
    const previous = phase.value;
    const previousVersion = available.value?.version;
    lastAttempt = Date.now();
    phase.value = "checking";
    error.value = "";
    try {
      const result = await api.checkUpdate();
      checkedAt.value = Date.now();
      available.value = result;
      phase.value = result ? "available" : "latest";
      // Manual checks only show the release. For background checks, recheck consent
      // and lock state because either may have changed during the request.
      if (result && automatic && data.vault?.unlocked && settings.values.autoCheckUpdates) {
        if (previousVersion !== result.version) {
          useToastStore().success(i18n.global.t("updates.new", { version: result.version }));
        }
        if (settings.values.autoDownloadUpdates) await download();
      }
    } catch (reason) {
      phase.value = previous;
      failure(reason);
    }
  }

  async function download() {
    if (ui.info.mobile || phase.value !== "available" || !available.value?.installable) return;
    phase.value = "downloading";
    error.value = "";
    progress.value = { downloaded: 0, total: null };
    try {
      await api.downloadUpdate(available.value.version, event => { progress.value = event; });
      phase.value = "ready";
    } catch (reason) {
      phase.value = "available";
      failure(reason);
    }
  }

  async function install(onExit = false) {
    if (ui.jobs || ui.dirtyEditors) { error.value = "active"; return; }
    if (phase.value !== "ready" || !available.value?.installable || !data.vault?.unlocked) return;
    phase.value = "installing";
    error.value = "";
    try {
      await api.installUpdate(available.value.version, onExit);
    } catch (reason) {
      phase.value = "ready";
      failure(reason);
    }
  }

  // Tauri awaits this callback before closing. Never initiate a close ourselves.
  async function onClose(event: { preventDefault(): void }) {
    if (phase.value === "installing") {
      event.preventDefault();
      return;
    }
    if (guardClose.value && (ui.jobs || ui.dirtyEditors || phase.value === "downloading" || await api.activeJobs().catch(() => true))) {
      event.preventDefault();
      confirmQuit.value = true;
      return;
    }
    if (installOnExit.value && phase.value === "ready" && data.vault?.unlocked) {
      await install(true);
    }
  }

  watch(() => guardClose.value || phase.value === "installing" || (installOnExit.value && phase.value === "ready"), (listen, _, cleanup) => {
    if (!listen || !isTauri() || ui.info.mobile) return;
    const subscription = getCurrentWindow().onCloseRequested(onClose).catch(failure);
    cleanup(() => { void subscription.then(unlisten => unlisten?.()); });
  });

  // Cancel future checks only. The in-flight request owns its phase until it settles.
  function stop() {
    clearTimeout(timer);
  }

  // Never prompt over a session or retry in a loop when GitHub is offline.
  function schedule() {
    stop();
    if (!isTauri() || !data.vault?.unlocked) return;
    const delay = Math.max(3000, lastAttempt + DAY - Date.now());
    timer = setTimeout(() => {
      if (settings.values.autoCheckUpdates && data.vault?.unlocked && phase.value !== "ready" && Date.now() - lastAttempt >= DAY) {
        void check(true);
      }
      if (data.vault?.unlocked) timer = setTimeout(schedule, DAY);
    }, delay);
  }

  return { guardClose, confirmQuit, requested, installOnExit, open, phase, busy, available, checkedAt, progress, error, check, download, install, schedule, stop };
});
