<script setup lang="ts">
import { computed } from "vue";
import { useUiStore } from "@/stores/ui";

const ui = useUiStore();
const groups = computed(() => {
  const mac = ui.info.os === "macos";
  const mod = mac ? "⌘" : "Ctrl+";
  const shift = mac ? "⇧⌘" : "Ctrl+Shift+";
  const term = mac ? mod : shift;
  return {
    workspace: [
      ["palette", shift + "P / K"], ["palettePlain", mod + "K"], ["cycle", "Ctrl+Tab / Ctrl+Shift+Tab"], ["jump", "Alt+0…9"],
      ["newHost", shift + "N"], ["duplicate", shift + "T"], ["close", shift + "W"], ["files", shift + "E"],
      ["settings", mod + ","], ["help", "F1 / " + mod + "/"],
    ],
    terminal: [
      ["copy", term + "C"], ["paste", term + "V"], ["cut", term + "X"], ["search", term + "F"],
      ["zoom", mod + "+ / − / 0"], ["selection", term + "B"], ["focus", "Alt+B / Ctrl × 2"], ["split", term + "D"],
    ],
    tools: [
      ["send", "Enter / Shift+Enter"], ["history", "↑ / ↓"], ["editor", mod + "S / F / H"], ["indent", "Tab / Shift+Tab"],
      ["range", "Shift + Click"], ["lock", shift + "L"],
    ],
  };
});
</script>

<template>
  <div class="space-y-4">
    <section v-for="(rows, group) in groups" :key="group">
      <h3 class="mb-2 text-xs font-semibold text-accent">{{ $t('keys.' + group) }}</h3>
      <dl class="grid gap-1.5 lg:grid-cols-2">
        <div v-for="[id, key] in rows" :key="id" class="flex min-h-9 items-center justify-between gap-2 rounded-lg border border-line bg-hover px-2.5 py-1.5 text-xs">
          <dt>{{ $t('keys.' + id) }}</dt><dd><kbd class="whitespace-nowrap rounded-md border border-line bg-canvas px-1.5 py-0.5 font-mono text-[11px]">{{ key }}</kbd></dd>
        </div>
      </dl>
    </section>
  </div>
</template>
