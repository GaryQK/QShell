<script setup lang="ts">
import { Activity, Bell, History, Plus, RefreshCw, Settings2, X } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useNasHealthStore } from "@/stores/nasHealth";
import AppDialog from "@/components/ui/AppDialog.vue";
import Sparkline from "@/components/Sparkline.vue";
import { defaults, labels, maximum, metrics, unit, validLimits } from "@/lib/alerts";
import { formatBytes } from "@/lib/format";
import { useDataStore } from "@/stores/data";
import { MAX_HOSTS, useMonitorStore } from "@/stores/monitors";
import { useToastStore } from "@/stores/toasts";

defineEmits<{ detail: [string, "metrics" | "history" | "diagnostics"] }>();
const data = useDataStore();
const board = useMonitorStore();
const nas = useNasHealthStore();
const { t } = useI18n();
const active = computed(() => board.alarms.length + nas.alarms.length);
const log = computed(() => [...board.events, ...nas.events].sort((a,b) => b.at - a.at));
function nasValue(row: typeof nas.events[number] | typeof nas.alarms[number]) {
  if (row.source === "raid") return t("pro.raidState." + row.value);
  if (row.source === "smart") return t("pro.driveState." + row.value);
  const suffix = row.source === "hot" ? " °C" : "%";
  return row.value + suffix + " · " + t("pro.alertLimit") + " " + row.limit + suffix;
}
const toasts = useToastStore();
const selected = ref("");
const editing = ref(false);
const draft = ref({ ...board.limits });
const showLog = ref(false);
const time = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
const choices = computed(() => data.hosts.filter(h => !board.cards.some(c => c.host === h.id)));
const live = computed(() => board.cards.filter(c => c.sample && !c.feed.error && !c.feed.stale).length);
const pct = (n?: number | null) => n == null ? "—" : n.toFixed(1) + "%";
function save() {
  if (!validLimits(draft.value)) return;
  try { board.configure(draft.value); editing.value = false; }
  catch (error) { toasts.error(error); }
}
</script>

<template>
  <div class="min-h-0 flex-1 overflow-auto p-4 tabular-nums">
    <div class="mx-auto max-w-[1600px] space-y-4">
      <div class="flex flex-wrap items-center gap-2">
        <select v-model="selected" class="q-input max-w-72!" :aria-label="$t('files.host')" :disabled="board.cards.length >= MAX_HOSTS">
          <option disabled value="">{{ $t('files.host') }}</option>
          <option v-for="h in choices" :key="h.id" :value="h.id">{{ h.name }} · {{ h.address }}</option>
        </select>
        <button class="q-btn q-btn-primary" :disabled="!selected || board.cards.length >= MAX_HOSTS" @click="board.add(selected); selected = ''"><Plus :size="15" />{{ $t('pro.watchHost') }}</button>
        <button v-if="board.cards.length" class="q-btn" @click="board.clearBoard()">{{ $t('pro.stopAllWatch') }}</button>
        <button class="q-btn ml-auto" @click="draft = { ...board.limits }; editing = true"><Settings2 :size="15" />{{ $t('pro.alertLimits') }}</button>
      </div>
      <p class="text-xs leading-relaxed text-muted">{{ $t('pro.boardHelp') }}</p>
      <div class="grid grid-cols-2 gap-2 rounded-xl border border-line bg-surface p-4 text-xs text-muted sm:grid-cols-4">
        <div>{{ $t('pro.watchTotal') }}<b class="ml-3 text-xl text-text">{{ board.cards.length }} / {{ MAX_HOSTS }}</b></div>
        <div>{{ $t('pro.watchLive') }}<b class="ml-3 text-xl text-success">{{ live }}</b></div>
        <div>{{ $t('pro.watchDown') }}<b class="ml-3 text-xl" :class="{ 'text-warning': board.offline }">{{ board.offline }}</b></div>
        <div>{{ $t('pro.watchActive') }}<b class="ml-3 text-xl" :class="{ 'text-danger': active }">{{ active }}</b></div>
      </div>
      <div v-if="board.cards.length" class="grid gap-3 md:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4">
        <article v-for="c in board.cards" :key="c.host" class="min-w-0 space-y-3 rounded-xl border bg-surface p-4 text-xs" :class="c.alarms.length ? 'border-danger/60' : 'border-line'">
          <header class="flex items-center gap-1">
            <span class="mr-1 size-2 shrink-0 rounded-full" :class="c.feed.error || c.feed.stale ? 'bg-warning' : c.sample ? 'bg-success' : 'bg-muted'" />
            <b class="mr-auto truncate text-sm" :title="c.name">{{ c.name }}</b>
            <span v-if="c.alarms.length" class="flex items-center gap-1 text-danger"><Bell :size="14" />{{ c.alarms.length }}</span>
            <button class="icon-btn" :title="$t('ops.metrics')" @click="$emit('detail',c.host,'metrics')"><Activity :size="15" /></button>
            <button class="icon-btn" :title="$t('ops.history')" @click="$emit('detail',c.host,'history')"><History :size="15" /></button>
            <button class="icon-btn" :title="$t('pro.stopWatch')" @click="board.remove(c.host)"><X :size="15" /></button>
          </header>
          <div v-if="c.feed.error || c.feed.stale" role="alert" class="flex items-center gap-2 rounded-lg bg-warning/10 p-2 text-warning">
            <span class="min-w-0 flex-1 break-words">{{ c.feed.error || $t('pro.stale') }}</span>
            <button class="icon-btn" :title="$t('common.retry')" @click="board.retry(c.host)"><RefreshCw :size="15" /></button>
          </div>
          <p v-else-if="!c.sample" class="py-8 text-center text-muted">{{ $t('metrics.loading') }}</p>
          <div v-if="c.sample && c.stats" class="space-y-2" :class="{ 'opacity-60': c.feed.error || c.feed.stale }">
            <div class="flex items-center justify-between gap-2">
              <span class="text-accent">CPU <b class="text-lg">{{ c.feed.history.length > 1 ? pct(c.sample.cpu) : '—' }}</b></span>
              <span class="text-accent-alt">{{ $t('metrics.memory') }} <b class="text-lg">{{ pct(c.stats.memory) }}</b></span>
            </div>
            <Sparkline class="text-accent" :max="100" :values="c.feed.history.slice(1).map(s => s.cpu)" :second="c.feed.history.every(s => s.memTotal > 0) ? c.feed.history.map(s => s.memUsed/s.memTotal*100) : undefined" />
            <div class="flex justify-between gap-2"><span class="truncate text-muted">{{ $t('metrics.disks') }} · {{ c.stats.fullest?.mount }}</span><b>{{ pct(c.stats.fullest?.value) }}</b></div>
            <div class="flex justify-between"><span class="text-muted">{{ $t('pro.temperature') }}</span>{{ c.sample.temperature == null ? '—' : c.sample.temperature.toFixed(1) + ' °C' }}</div>
            <div class="flex flex-wrap justify-between gap-1"><span class="text-muted">{{ $t('metrics.network') }}</span><span v-if="c.feed.history.length > 1 && Object.keys(c.sample.interfaces ?? {}).length">↓ {{ formatBytes(c.sample.rx) }}/s · ↑ {{ formatBytes(c.sample.tx) }}/s</span><span v-else>—</span></div>
            <div class="flex justify-between border-t border-line pt-2 text-muted"><span>{{ $t('pro.latestSample') }}</span>{{ time.format(c.feed.at) }}</div>
          </div>
        </article>
      </div>
      <p v-else class="py-10 text-center text-muted">{{ $t('pro.boardEmpty') }}</p>
      <section class="rounded-xl border border-line bg-surface p-3 text-xs">
        <div class="mb-2 flex flex-wrap items-center gap-1">
          <button class="seg" :aria-selected="!showLog" @click="showLog = false"><Bell :size="15" />{{ $t('pro.alertCenter') }} · {{ board.unread + nas.unread }}</button>
          <button class="seg" :aria-selected="showLog" @click="showLog = true"><History :size="15" />{{ $t('pro.alertLog') }} · {{ log.length }}</button>
          <button v-if="showLog && log.length" class="ml-auto text-muted" @click="board.events = []; nas.events = []">{{ $t('pro.clearEvents') }}</button>
        </div>
        <p v-if="nas.alarms.length || nas.events.length" class="mb-2 text-muted">{{ $t('pro.nasBoardHint') }}</p>
        <div v-if="!showLog" class="max-h-72 overflow-auto">
          <div v-for="a in nas.alarms" :key="JSON.stringify([a.host,a.source,a.device])" class="flex flex-wrap items-center gap-3 border-t border-line p-2">
            <time class="text-muted" :title="new Date(a.since).toLocaleString()">{{ $t('pro.driveAt', { time: new Date(a.at).toLocaleString() }) }}</time>
            <b>{{ data.hosts.find(h => h.id === a.host)?.name }}</b>
            <span>{{ $t('pro.nas_' + a.source) }} · {{ a.device }}</span>
            <span :class="a.missing ? 'text-warning' : 'text-danger'">{{ nasValue(a) }} <template v-if="a.missing">· {{ $t('pro.alertPending') }}</template></span>
            <button class="ml-auto text-accent hover:underline" @click="$emit('detail', a.host, 'diagnostics')">{{ $t('pro.diagnostics') }}</button>
            <button class="q-btn" :disabled="a.acknowledged" @click="a.acknowledged = true">{{ $t(a.acknowledged ? 'pro.acknowledged' : 'pro.ack') }}</button>
          </div>
          <p v-if="!active" class="p-4 text-center text-muted">{{ $t('pro.noActive') }}</p>
          <div v-for="{ host, name, alarm } in board.alarms" :key="JSON.stringify([host,alarm.metric,alarm.mount])" class="flex flex-wrap items-center gap-3 border-t border-line p-2">
            <time class="text-muted" :title="new Date(alarm.since).toLocaleString()">{{ time.format(alarm.since) }}</time><b>{{ name }}</b>
            <span class="break-all">{{ $t(labels[alarm.metric]) }} {{ alarm.mount }}</span>
            <span class="text-danger">{{ alarm.missing ? $t('pro.alertPending') : alarm.value.toFixed(1) + unit(alarm.metric) }}</span>
            <span class="text-muted">{{ $t('pro.alertLimit') }} {{ board.limits[alarm.metric] }}{{ unit(alarm.metric) }}</span>
            <button class="q-btn ml-auto" :disabled="alarm.acknowledged" @click="alarm.acknowledged = true">{{ $t(alarm.acknowledged ? 'pro.acknowledged' : 'pro.ack') }}</button>
          </div>
        </div>
        <div v-else class="max-h-72 overflow-auto">
          <p v-if="!log.length" class="p-4 text-center text-muted">{{ $t('pro.noEvents') }}</p>
          <div v-for="(e,i) in log" :key="i" class="flex flex-wrap items-center gap-3 border-t border-line p-2">
            <time class="text-muted" :title="new Date(e.at).toLocaleString()">{{ time.format(e.at) }}</time>
            <span v-if="'source' in e && e.adjusted" class="text-muted">{{ $t('pro.nasAdjusted') }}</span>
            <span v-else :class="e.raised ? 'text-danger' : 'text-success'">{{ $t(e.raised ? 'pro.alertRaised' : 'pro.alertRecovered') }}</span>
            <b>{{ data.hosts.find(h => h.id === e.host)?.name }}</b>
            <span v-if="'source' in e">{{ $t('pro.nas_' + e.source) }} · {{ e.device }} · {{ nasValue(e) }}</span>
            <template v-else>
              <span class="break-all">{{ $t(labels[e.metric]) }} {{ e.mount }}</span>
              <span>{{ e.value.toFixed(1) }}{{ unit(e.metric) }}</span><span class="text-muted">{{ $t('pro.alertLimit') }} {{ e.limit }}{{ unit(e.metric) }}</span>
            </template>
          </div>
        </div>
      </section>
    </div>
    <AppDialog v-model:open="editing" :title="$t('pro.alertLimits')" :description="$t('pro.rulesHelp')">
      <form id="alert-limits" class="grid grid-cols-2 gap-4" @submit.prevent="save">
        <label v-for="k in metrics" :key="k">{{ $t(labels[k]) }} ({{ unit(k) }})
          <input v-model.number="draft[k]" type="number" class="q-input mt-1" min="0" :max="maximum(k)" required />
        </label>
      </form>
      <template #footer>
        <button class="q-btn mr-auto" @click="draft = { ...defaults }">{{ $t('pro.deviceDefaults') }}</button>
        <button class="q-btn" @click="editing = false">{{ $t('common.cancel') }}</button>
        <button class="q-btn q-btn-primary" type="submit" form="alert-limits" :disabled="!validLimits(draft)">{{ $t('common.save') }}</button>
      </template>
    </AppDialog>
  </div>
</template>
