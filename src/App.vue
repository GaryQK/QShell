<script setup lang="ts">
import { defineAsyncComponent, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { rememberBounds } from "@/lib/windowBounds";
import ShortcutList from "@/components/shell/ShortcutList.vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import CommandPalette from "@/components/shell/CommandPalette.vue";
import MobileHeader from "@/components/shell/MobileHeader.vue";
import MobileNav from "@/components/shell/MobileNav.vue";
import NavRail from "@/components/shell/NavRail.vue";
import StatusBar from "@/components/shell/StatusBar.vue";
import TitleBar from "@/components/shell/TitleBar.vue";
import ToastStack from "@/components/ui/ToastStack.vue";
import FilesView from "@/features/files/FilesView.vue";
import SudoDialog from "@/features/ops/SudoDialog.vue";
import TerminalView from "@/features/terminal/TerminalView.vue";
import VaultDialog from "@/features/vault/VaultDialog.vue";
import VaultGate from "@/features/vault/VaultGate.vue";
import { api } from "@/lib/api";
import { system } from "@/lib/system";
import { useDataStore } from "@/stores/data";
import { useSettingsStore } from "@/stores/settings";
import { useSyncStore } from "@/stores/sync";
import { useToastStore } from "@/stores/toasts";
import { useUpdateStore } from "@/stores/updates";
import { useUiStore, type ViewId } from "@/stores/ui";

const ui = useUiStore();
// Load these on first use, then retain their selected host, filters and drafts.
const DockerView = defineAsyncComponent(() => import("@/features/docker/DockerView.vue"));
const OpsView = defineAsyncComponent(() => import("@/features/ops/OpsView.vue"));
const SyncView = defineAsyncComponent(() => import("@/features/sync/SyncView.vue"));
const SettingsDialog = defineAsyncComponent(() => import("@/features/settings/SettingsDialog.vue"));
const visited = reactive(new Set<ViewId>());
watch(() => ui.view, view => visited.add(view), { immediate: true, flush: "sync" });
const settingsUsed = ref(false);
watch(() => ui.settingsOpen, open => { if (open) settingsUsed.value = true; }, { flush: "sync" });
const data = useDataStore();
const settings = useSettingsStore();
const sync = useSyncStore();
const toasts = useToastStore();
const updates = useUpdateStore();

watch(() => data.vault?.unlocked, (unlocked) => {
  if (unlocked) {
    system?.requestLocalNetwork();
    void sync.start().catch(toasts.error);
  }
  else ui.shortcutsOpen = ui.paletteOpen = ui.settingsOpen = ui.vaultOpen = false;
});

watch(() => data.vault?.unlocked && settings.values.autoCheckUpdates, enabled => {
  if (enabled) updates.schedule();
  else updates.stop();
});

let lastInput = Date.now();
const touch = () => (lastInput = Date.now());
const events = ["keydown", "pointerdown", "wheel"] as const;
const timer = setInterval(async () => {
  const minutes = settings.values.autoLock;
  if (!minutes || data.vault?.mode !== "password" || !data.vault.unlocked) return;
  if (Date.now() - lastInput > minutes * 60_000) await data.applyVault(await api.vaultLock());
}, 10_000);

let stopBounds: (()=>void) | undefined;
async function tray() {
  try { await api.tray(); updates.confirmQuit=false; } catch(e) {toasts.error(e);}
}
onMounted(async () => {
  for (const name of events) window.addEventListener(name, touch, { capture: true, passive: true });
  await ui.loadInfo();
  if (isTauri() && !ui.info.mobile) {
    updates.guardClose = true;
    void rememberBounds().then(stop => stopBounds=stop).catch(toasts.error);
  }
  await settings.load().catch(toasts.error);
  await data.start();
});
onBeforeUnmount(() => {
  stopBounds?.();
  updates.stop();
  clearInterval(timer);
  for (const name of events) window.removeEventListener(name, touch, true);
});
</script>

<template>
  <div class="q-backdrop flex h-full flex-col" style="padding-top: env(safe-area-inset-top)">
    <TitleBar v-if="!ui.info.mobile" />
    <VaultGate v-if="!data.vault?.unlocked" class="flex-1" />
    <!-- Hidden, not removed: locking must not end running sessions. -->
    <template v-if="data.vault">
      <MobileHeader v-show="data.vault.unlocked" class="md:hidden" />
      <div v-show="data.vault.unlocked" class="flex min-h-0 flex-1">
        <NavRail class="max-md:hidden" />
        <main class="relative min-w-0 flex-1">
          <TerminalView v-show="ui.view === 'terminal'" />
          <FilesView v-show="ui.view === 'files'" />
          <div v-if="visited.has('ops')" v-show="ui.view === 'ops'" class="h-full"><OpsView /></div>
          <div v-if="visited.has('docker')" v-show="ui.view === 'docker'" class="h-full"><DockerView /></div>
          <div v-if="visited.has('sync')" v-show="ui.view === 'sync'" class="h-full"><SyncView /></div>
        </main>
      </div>
      <StatusBar v-show="data.vault.unlocked" class="max-md:hidden" />
      <MobileNav v-show="data.vault.unlocked && !ui.keyboardOpen" class="md:hidden" />
      <CommandPalette />
      <AppDialog v-model:open="ui.shortcutsOpen" width="800px" :title="$t('keys.title')"><ShortcutList /></AppDialog>
      <VaultDialog v-model:open="ui.vaultOpen" />
      <SettingsDialog v-if="settingsUsed" v-model:open="ui.settingsOpen" />
    </template>
    <AppDialog allow-locked v-model:open="updates.confirmQuit" :title="$t('pro.quitTitle')" :description="$t('pro.quitHint')">
      <template #footer>
        <button class="q-btn" @click="updates.confirmQuit=false">{{ $t('common.cancel') }}</button>
        <button class="q-btn q-btn-primary" @click="tray">{{ $t('pro.tray') }}</button>
        <button class="q-btn text-danger!" @click="getCurrentWindow().destroy().catch(toasts.error)">{{ $t('pro.quit') }}</button>
      </template>
    </AppDialog>
    <SudoDialog />
    <ToastStack />
  </div>
</template>
