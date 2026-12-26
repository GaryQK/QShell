<script setup lang="ts">
import { Activity, Cpu, HardDrive, MemoryStick, Network, ChartNoAxesColumn, RefreshCw } from "@lucide/vue";
import { computed, shallowRef, watch, watchEffect } from "vue";
import Sparkline from "@/components/Sparkline.vue";
import { useMonitorStore } from "@/stores/monitors";
import type { Sample } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { useSessionStore } from "@/stores/sessions";
import { useUiStore } from "@/stores/ui";
import { useDataStore } from "@/stores/data";

const monitors = useMonitorStore();
const data = useDataStore();
const props = defineProps<{ follow?: string }>();
const sessions = useSessionStore();
const ui = useUiStore();
const session = computed(() => sessions.active);
function locate(pid: number) {
  ui.processLink = { target: target.value, pid };
  ui.view = "ops";
}
// Only follow sessions that are open, so that the panel never starts a login.
const target = computed(() => !data.vault?.unlocked ? "" : props.follow ?? (ui.view === "terminal" && session.value?.status === "open" ? session.value.target : ""));
const feed = computed(() => monitors.feeds.get(target.value));
// Readings go on while the window is hidden, for alerts and for the graphs
// afterwards, but drawing them would be wasted.
const history = shallowRef<Sample[]>([]);
watchEffect(() => { if (!ui.hidden) history.value = feed.value?.history ?? []; });
const error = computed(() => feed.value?.error);
const now = computed(() => history.value.at(-1));
const memory = computed(() => (now.value?.memTotal ? (now.value.memUsed / now.value.memTotal) * 100 : 0));
const uptime = computed(() => {
  const minutes = Math.floor((now.value?.uptime ?? 0) / 60);
  return { d: Math.floor(minutes / 1440), h: Math.floor(minutes / 60) % 24, m: minutes % 60 };
});
const swap = computed(() => now.value?.swapTotal ? now.value.swapUsed / now.value.swapTotal * 100 : 0);
const level = (percent: number) => (percent >= 90 ? "text-danger" : percent >= 75 ? "text-warning" : "text-success");

watch(target, (host, _, cleanup) => {
  if (!host) return;
  monitors.acquire(host);
  cleanup(() => monitors.release(host));
}, { immediate: true });
</script>

<template>
  <div class="flex h-full min-h-0 flex-col text-xs tabular-nums">
    <header class="flex h-11 shrink-0 items-center gap-2 border-b border-line px-3.5">
      <Activity :size="16" class="text-success" /><h2 class="text-[13px] font-semibold">{{ $t('metrics.title') }}</h2>
      <span class="ml-auto rounded-full bg-hover px-2 py-0.5 font-mono text-[10px] text-muted" :class="{ 'bg-success/10! text-success!': now && !error && !feed?.stale }">{{ now && !error && !feed?.stale ? '● LIVE' : $t('metrics.idle') }}</span>
    </header>
    <div class="min-h-0 flex-1 space-y-2 overflow-auto p-2.5">
      <div v-if="error || feed?.stale" class="flex items-center gap-1 rounded-lg bg-danger/10 p-2 text-danger" role="alert">
        <span class="min-w-0 flex-1 break-words" data-selectable>{{ error || $t('pro.stale') }}</span>
        <button class="icon-btn" :aria-label="$t('common.retry')" @click="monitors.retry(target)"><RefreshCw :size="14" /></button>
      </div>
      <div v-if="!now && !error" class="grid h-full place-content-center justify-items-center gap-3 px-5 text-center text-muted">
        <Activity :size="26" :class="{ 'animate-pulse': target }" />{{ $t(target ? 'metrics.loading' : 'metrics.empty') }}
      </div>
      <template v-if="now">
        <section class="space-y-1" data-selectable>
          <div class="flex items-center gap-2"><strong class="truncate text-[13px]">{{ now.host }}</strong><span class="ml-auto shrink-0 text-muted">{{ $t('metrics.cores', { n: now.cores.length || '—' }) }}</span></div>
          <p class="truncate text-muted" :title="now.os">{{ now.kernel }} · {{ now.os || 'Linux' }}</p>
          <p class="text-muted">{{ $t('metrics.uptime', uptime) }}</p>
          <p class="font-mono text-accent">{{ $t('metrics.load') }} &nbsp;{{ now.load.map(v => v.toFixed(2)).join(' / ') }}</p>
        </section>
        <section>
          <h3><Cpu :size="14" />{{ $t('metrics.cpu') }}<b :class="level(now.cpu)">{{ now.cpu.toFixed(1) }}%</b></h3>
          <div v-if="now.temperature != null" class="legend">{{ $t('pro.temperature') }}<span>{{ now.temperature.toFixed(1) }} °C</span></div>
          <Sparkline class="graph h-16! text-success" :values="history.map(s => s.cpu)" :max="100" />
          <div v-if="now.cores.length > 1" class="mt-1.5 flex gap-1">
            <div v-for="(core,i) in now.cores" :key="i" class="track flex-1" :title="'CPU ' + i + ': ' + core.toFixed(1) + '%'"><i :class="level(core)" :style="{ width: core + '%' }" /></div>
          </div>
        </section>
        <section>
          <h3><MemoryStick :size="14" />{{ $t('metrics.memory') }}<b :class="level(memory)">{{ memory.toFixed(1) }}%</b></h3>
          <div class="track mt-2"><i :class="level(memory)" :style="{ width: memory + '%' }" /></div>
          <div class="legend"><span>{{ formatBytes(now.memUsed) }}</span><span>{{ formatBytes(now.memTotal) }}</span></div>
          <div class="legend"><span>{{ $t('metrics.swap') }} · {{ formatBytes(now.swapUsed) }} / {{ formatBytes(now.swapTotal) }}</span>{{ swap.toFixed(0) }}%</div>
          <div class="track mt-1"><i class="text-accent" :style="{ width: swap + '%' }" /></div>
        </section>
        <section>
          <h3><Network :size="14" />{{ $t('metrics.network') }}<span class="ml-auto text-[11px] text-accent">↓ {{ formatBytes(now.rx) }}/s</span><span class="text-[11px] text-accent-alt">↑ {{ formatBytes(now.tx) }}/s</span></h3>
          <Sparkline class="graph text-accent" :values="history.map(s => s.rx)" :second="history.map(s => s.tx)" />
          <div class="legend">{{ $t('metrics.total') }}<span>↓ {{ formatBytes(now.rxTotal) }}</span><span>↑ {{ formatBytes(now.txTotal) }}</span></div>
          <div v-for="(rates,name) in now.interfaces" :key="name" class="legend"><span>{{ name }}</span><span>↓ {{ formatBytes(rates[0]) }}/s · ↑ {{ formatBytes(rates[1]) }}/s</span></div>
          <div class="legend border-t border-line pt-1.5 font-mono"><span v-for="(state,i) in ['ESTAB','LISTEN','TW']" :key="state">{{ state }} <strong class="text-text">{{ now.tcp?.[i] ?? '—' }}</strong></span></div>
        </section>
        <section>
          <h3 class="mb-1"><ChartNoAxesColumn :size="14" />{{ $t('metrics.top') }}<span class="ml-auto text-[11px] text-muted">{{ $t('metrics.locate') }}</span></h3>
          <p v-if="!now.top.length" class="py-2 text-muted">{{ history.length === 1 ? $t('metrics.loading') : '—' }}</p>
          <button v-for="p in now.top" :key="p.pid" class="flex h-6 w-full items-center gap-2 rounded px-1 text-left hover:bg-hover" @click="locate(p.pid)">
            <span class="flex-1 truncate">{{ p.name }}</span><span class="font-mono text-[11px] text-muted">{{ p.pid }}</span><strong class="w-14 text-right" :class="level(p.cpu)">{{ p.cpu.toFixed(1) }}%</strong>
          </button>
        </section>
        <section v-if="now.io"><h3><HardDrive :size="14" />{{ $t('pro.io') }}</h3>
          <div class="legend"><span>{{ formatBytes(now.io[0]) }}/s</span><span>{{ formatBytes(now.io[1]) }}/s</span></div>
          <Sparkline class="graph text-accent" :values="history.map(s => s.io?.[0] ?? 0)" :second="history.map(s => s.io?.[1] ?? 0)" />
        </section>
        <section v-if="now.disks.length">
          <h3><HardDrive :size="14" />{{ $t('metrics.disks') }}<b class="text-muted">{{ now.disks.length }}</b></h3>
          <div v-for="disk in now.disks" :key="disk.mount" class="mt-2">
            <div class="mb-1 flex gap-2"><span class="flex-1 truncate font-mono" :title="disk.mount">{{ disk.mount }}</span>{{ (disk.used / disk.total * 100).toFixed(0) }}%</div>
            <div class="track"><i :class="level(disk.used / disk.total * 100)" :style="{ width: disk.used / disk.total * 100 + '%' }" /></div>
            <p class="mt-1 text-[11px] text-muted">{{ formatBytes(disk.used) }} / {{ formatBytes(disk.total) }}</p>
          </div>
        </section>
      </template>
    </div>
  </div>
</template>

<style scoped>
section { border: 1px solid var(--color-line); border-radius: 12px; padding: 10px 11px; background: color-mix(in srgb, var(--q-raised) 68%, transparent); }
h3 { display: flex; align-items: center; gap: 6px; font-weight: 500; }
h3 b { margin-left: auto; font-size: 13px; }
.graph { margin-top: 7px; padding: 4px; border: 1px solid var(--color-line); border-radius: 7px; background: var(--q-base); }
.track { overflow: hidden; border-radius: 6px; height: 5px; background: var(--color-hover); }
.track i { display: block; height: 100%; border-radius: inherit; background: currentColor; }
.legend { display: flex; justify-content: space-between; margin-top: 6px; font-size: 11px; color: var(--q-muted); }
</style>
