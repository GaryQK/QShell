<script setup lang="ts">
import { PanelBottomClose, Minus, Search, Square, X } from "@lucide/vue";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api } from "@/lib/api";
import { useToastStore } from "@/stores/toasts";
import { computed } from "vue";
import logo from "@/assets/logo.svg";
import { useUiStore } from "@/stores/ui";

const toasts = useToastStore();
const ui = useUiStore();
const isMac = computed(() => ui.info.os === "macos");
const win = isTauri() ? getCurrentWindow() : null;
</script>

<template>
  <header
    data-tauri-drag-region
    class="grid h-11 shrink-0 grid-cols-[1fr_auto_1fr] items-center border-b border-line"
  >
    <div class="pointer-events-none flex items-center gap-2.5" :class="isMac ? 'pl-20' : 'pl-4'">
      <img :src="logo" alt="" class="size-6" />
      <span class="font-semibold tracking-tight">QShell</span>
      <span class="text-muted">{{ $t(`nav.${ui.view}`) }}</span>
    </div>

    <button
      class="flex h-7 w-[min(38vw,400px)] items-center gap-2 rounded-lg border border-line bg-hover px-3 text-muted transition-colors hover:text-text"
      @click="ui.paletteOpen = true"
    >
      <Search :size="14" />
      <span class="truncate">{{ $t("palette.hint") }}</span>
      <kbd class="ml-auto font-mono text-[11px] opacity-70">{{ isMac ? "⇧⌘P" : "Ctrl+Shift+P" }}</kbd>
    </button>

    <div v-if="!isMac" class="flex h-full justify-self-end">
      <button class="win-btn" :title="$t('pro.tray')" @click="api.tray().catch(toasts.error)"><PanelBottomClose :size="14" /></button>
      <button class="win-btn" :aria-label="$t('window.minimize')" @click="win?.minimize()">
        <Minus :size="15" />
      </button>
      <button class="win-btn" :aria-label="$t('window.maximize')" @click="win?.toggleMaximize()">
        <Square :size="12" />
      </button>
      <button class="win-btn win-close" :aria-label="$t('window.close')" @click="win?.close()">
        <X :size="16" />
      </button>
    </div>
  </header>
</template>

<style scoped>
.win-btn {
  display: grid;
  width: 46px;
  height: 100%;
  place-items: center;
  color: var(--q-muted);
  transition: background 0.12s, color 0.12s;
}
.win-btn:hover {
  background: color-mix(in srgb, var(--q-text) 9%, transparent);
  color: var(--q-text);
}
.win-close:hover {
  background: #e5484d;
  color: #fff;
}
</style>
