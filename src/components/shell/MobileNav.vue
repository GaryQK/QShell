<script setup lang="ts">
import { useUiStore } from "@/stores/ui";
import { navItems } from "./nav";

const ui = useUiStore();
</script>

<template>
  <nav
    class="grid shrink-0 grid-cols-5 border-t border-line bg-surface px-2 pt-1.5"
    style="padding-bottom: max(6px, env(safe-area-inset-bottom))"
  >
    <button
      v-for="item in navItems"
      :key="item.id"
      class="flex h-12 flex-col items-center justify-center gap-1 rounded-xl text-[11px] transition-colors"
      :class="ui.view === item.id ? 'text-accent' : 'text-muted'"
      :aria-current="ui.view === item.id ? 'page' : undefined"
      @click="ui.view = item.id"
    >
      <component :is="item.icon" :size="21" :stroke-width="1.8" />
      {{ $t(`nav.${item.id}`) }}
    </button>
  </nav>
</template>
