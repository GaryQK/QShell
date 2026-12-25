<script setup lang="ts">
import { computed } from "vue";
import { ArrowDown, ArrowUp, Cpu, HardDrive, MemoryStick } from "@lucide/vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Sparkline from "@/components/Sparkline.vue";
import { formatBytes } from "@/lib/format";
import type { History, Point } from "@/lib/containerStats";

const props = defineProps<{ title: string; history?: History }>();
defineEmits<{ close: [] }>();
const fields = [
  ["cpu", "metrics.cpu", Cpu, "text-accent"], ["memory", "metrics.memory", MemoryStick, "text-accent-alt"],
  ["rx", "pro.netReceive", ArrowDown, "text-success"], ["tx", "pro.netSend", ArrowUp, "text-accent"],
  ["read", "pro.diskRead", HardDrive, "text-accent-alt"], ["write", "pro.diskWrite", HardDrive, "text-warning"],
] as const;
const clock = (at: number) => new Date(at).toLocaleTimeString();
const cards = computed(() => fields.map(([key, label, icon, color]) => {
  const points = props.history?.points ?? [];
  // Plot only the current continuous run; an unavailable reading is not zero.
  const values: number[] = [];
  for (let i = points.length - 1; i >= 0; i--) {
    const value = points[i]![key];
    if (value == null) break;
    values.unshift(value);
  }
  return { key, label, icon, color, values, peak: values.length ? Math.max(...values) : null };
}));
function display(key: keyof Point, value: number | null | undefined) {
  if (value == null) return "—";
  return key === "cpu" ? value.toFixed(1) + "%" : formatBytes(value) + (key === "memory" ? "" : "/s");
}
</script>
<template>
  <AppDialog :open="true" :title="title" :description="$t('pro.trendHint')" width="800px" @update:open="$emit('close')">
    <div v-if="history" class="mb-3 flex flex-wrap justify-between gap-2 text-xs tabular-nums text-muted">
      <span>{{ clock(history.points[0]!.at) }} – {{ clock(history.current.at) }}</span>
      <span>{{ $t('pro.trendSamples', { n: history.points.length }) }}</span>
    </div>
    <p v-else class="mb-3 text-xs text-warning">{{ $t('pro.noStats') }}</p>
    <div class="grid gap-3 sm:grid-cols-2">
      <div v-for="card in cards" :key="card.key" class="rounded-xl border border-line bg-hover/30 p-3 tabular-nums">
        <div class="flex items-center gap-2 text-xs text-muted">
          <component :is="card.icon" :size="15" :class="card.color" />{{ $t(card.label) }}
          <span v-if="card.peak != null" class="ml-auto">{{ $t('pro.peak') }} {{ display(card.key, card.peak) }}</span>
        </div>
        <div class="my-2 text-xl font-semibold">{{ display(card.key, card.values.at(-1)) }}
          <span v-if="card.key === 'memory' && history?.previous.memory_stats?.limit" class="text-xs font-normal text-muted">/ {{ formatBytes(history.previous.memory_stats.limit) }}</span>
        </div>
        <Sparkline v-if="card.values.length > 1" :class="card.color" :values="card.values" />
        <p v-else class="flex h-12 items-center border-b border-dashed border-line text-xs text-muted">{{ $t(!history || history.points.length < 2 || card.values.length ? 'pro.trendWaiting' : 'pro.counterUnavailable') }}</p>
      </div>
    </div>
  </AppDialog>
</template>
