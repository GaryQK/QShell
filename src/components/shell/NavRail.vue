<script setup lang="ts">
import { PanelLeft, PanelRight, Settings, ShieldCheck } from "@lucide/vue";
import { useUiStore } from "@/stores/ui";
import { navItems } from "./nav";

const ui = useUiStore();
</script>

<template>
  <nav class="flex w-[68px] shrink-0 flex-col items-center gap-1 border-r border-line py-3">
    <button
      v-for="item in navItems"
      :key="item.id"
      class="rail-item"
      :class="{ active: ui.view === item.id }"
      :aria-current="ui.view === item.id ? 'page' : undefined"
      @click="ui.view = item.id"
    >
      <component :is="item.icon" :size="19" :stroke-width="1.8" />
      <span>{{ $t(`nav.${item.id}`) }}</span>
    </button>

    <div class="mt-auto flex flex-col items-center gap-1">
      <template v-if="ui.view === 'terminal'">
        <button class="rail-icon" :title="$t('nav.toggleHosts')" :aria-label="$t('nav.toggleHosts')" :aria-pressed="ui.hostsOpen" @click="ui.hostsOpen = !ui.hostsOpen">
          <PanelLeft :size="18" :stroke-width="1.8" />
        </button>
        <button class="rail-icon" :title="$t('nav.toggleMetrics')" :aria-label="$t('nav.toggleMetrics')" :aria-pressed="ui.metricsOpen" @click="ui.metricsOpen = !ui.metricsOpen">
          <PanelRight :size="18" :stroke-width="1.8" />
        </button>
      </template>
      <button class="rail-icon" :title="$t('nav.vault')" :aria-label="$t('nav.vault')" @click="ui.vaultOpen = true">
        <ShieldCheck :size="18" :stroke-width="1.8" />
      </button>
      <button class="rail-icon" :title="$t('nav.settings')" :aria-label="$t('nav.settings')" @click="ui.settingsOpen = true">
        <Settings :size="18" :stroke-width="1.8" />
      </button>
    </div>
  </nav>
</template>

<style scoped>
.rail-item {
  display: flex;
  width: 54px;
  height: 50px;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 4px;
  border-radius: 13px;
  color: var(--q-muted);
  font-size: 10.5px;
  transition: background 0.18s, color 0.18s;
}
.rail-item:hover,
.rail-icon:hover {
  background: color-mix(in srgb, var(--q-text) 6%, transparent);
  color: var(--q-text);
}
.rail-item.active {
  background: color-mix(in srgb, var(--q-accent) 14%, transparent);
  color: var(--q-accent);
}
.rail-icon {
  display: grid;
  width: 38px;
  height: 36px;
  place-items: center;
  border-radius: 11px;
  color: var(--q-muted);
  transition: background 0.18s, color 0.18s;
}
.rail-icon[aria-pressed="true"] {
  color: var(--q-text);
}
</style>
