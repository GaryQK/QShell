<script setup lang="ts">
import { Search, Settings, ShieldCheck } from "@lucide/vue";
import { useUiStore } from "@/stores/ui";

const ui = useUiStore();
</script>

<template>
  <header class="flex h-12 shrink-0 items-center gap-1 border-b border-line pr-2 pl-4">
    <h1 class="flex-1 text-base font-semibold">{{ $t(`nav.${ui.view}`) }}</h1>
    <button class="icon-btn size-10!" :aria-label="$t('palette.hint')" @click="ui.paletteOpen = true"><Search :size="19" /></button>
    <button class="icon-btn size-10!" :aria-label="$t('nav.vault')" @click="ui.vaultOpen = true"><ShieldCheck :size="19" /></button>
    <button class="icon-btn size-10!" :aria-label="$t('nav.settings')" @click="ui.settingsOpen = true"><Settings :size="19" /></button>
  </header>
</template>
