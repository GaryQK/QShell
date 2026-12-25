import { defineStore } from "pinia";
import { ref, watch } from "vue";
import { api, type SyncStatus } from "@/lib/api";
import { useDataStore } from "./data";
import { useSettingsStore } from "./settings";
import { errorText } from "./toasts";

const EDIT_DELAY = 3_000;
const INTERVAL = 5 * 60_000;

export const useSyncStore = defineStore("sync", () => {
  const data = useDataStore();
  const settings = useSettingsStore();
  const status = ref<SyncStatus | null>(null);
  const running = ref(false);
  const error = ref("");
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function refresh() {
    status.value = await api.syncStatus();
  }

  async function run() {
    clearTimeout(timer);
    if (running.value) return;
    running.value = true;
    error.value = "";
    try {
      const changed = await api.syncNow();
      if (changed) {
        await data.refresh();
        await settings.load();
      }
      await refresh();
    } catch (e) {
      error.value = errorText(e);
    } finally {
      running.value = false;
    }
  }

  function schedule(delay = EDIT_DELAY) {
    if (!status.value?.auto || status.value.backend.kind === "off" || !data.vault?.unlocked) return;
    clearTimeout(timer);
    timer = setTimeout(run, delay);
  }

  /** Called once the vault is open. */
  async function start() {
    await refresh();
    schedule(1_000);
  }

  watch(() => [data.edits, settings.saved], () => schedule());
  setInterval(() => schedule(0), INTERVAL);

  return { status, running, error, refresh, run, start };
});
