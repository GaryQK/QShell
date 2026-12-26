<script setup lang="ts">
import { dateFormat } from "@/lib/dates";
import { Activity, CirclePause, CirclePlay, RotateCw, Trash2 } from "@lucide/vue";
import { computed, onMounted, ref } from "vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, type HistoryAction, type HistoryWindow, type MetricHistory } from "@/lib/api";
import { errorText } from "@/stores/toasts";
import { series } from "./history";

// The parent keys this view by saved host and unmounts it on vault lock.
const props = defineProps<{ target: string }>();
defineEmits<{ live: [] }>();
const windows = [1, 24, 168] as const;
const hours = ref<HistoryWindow>(1);
const history = ref<MetricHistory>();
const quick = props.target.startsWith("quick:");
const busy = ref(false);
const confirm = ref(false);
const error = ref("");
const metrics = [
  ["cpu", "metrics.cpu"], ["memory", "metrics.memory"],
  ["rx", "pro.historyRx"], ["tx", "pro.historyTx"],
  ["reading", "pro.historyRead"], ["writing", "pro.historyWrite"],
  ["temperature", "pro.temperature"],
] as const;
const charts = computed(() => history.value ? metrics.map(([key, label]) => ({ key, label, ...series(history.value!, key) })) : []);
const samples = computed(() => history.value?.points.reduce((sum, p) => sum + p.count, 0) ?? 0);
const time = dateFormat({ month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });

// Serialize actions so that a slow read cannot revert a pause or clear.
async function load(action: HistoryAction = "read", range = hours.value) {
  if (quick || busy.value) return;
  busy.value = true;
  confirm.value = false;
  error.value = "";
  try {
    history.value = await api.metricHistory(props.target, range, action);
    hours.value = range;
  } catch (e) { error.value = errorText(e); }
  finally { busy.value = false; }
}
onMounted(() => load());
</script>

<template>
  <p v-if="quick" class="m-auto text-muted">{{ $t('pro.historySaved') }}</p>
  <section v-else class="min-h-0 flex-1 overflow-auto p-4">
    <div class="mx-auto max-w-6xl space-y-4">
      <div class="flex flex-wrap items-center gap-2">
        <div class="mr-auto flex gap-1 rounded-lg bg-surface p-1">
          <button v-for="h in windows" :key="h" class="seg" :disabled="busy" :aria-selected="hours === h" @click="load('read',h)">{{ $t('pro.range'+h) }}</button>
        </div>
        <button class="icon-btn" :title="$t('files.refresh')" :disabled="busy" @click="load()"><RotateCw :size="15" :class="{ 'animate-spin': busy }" /></button>
        <button class="q-btn" @click="$emit('live')"><Activity :size="15" />{{ $t('pro.historyLive') }}</button>
        <button v-if="history" class="q-btn" :class="{ 'q-btn-primary': !history.enabled }" :disabled="busy" @click="load(history.enabled ? 'pause' : 'enable')">
          <component :is="history.enabled ? CirclePause : CirclePlay" :size="15" />{{ $t(history.enabled ? 'pro.pauseHistory' : 'pro.recordHistory') }}
        </button>
        <button class="icon-btn hover:text-danger!" :disabled="busy || !history" :title="$t('pro.historyClear')" @click="confirm = true"><Trash2 :size="15" /></button>
      </div>
      <p class="rounded-xl border border-line bg-surface px-4 py-3 text-xs leading-relaxed text-muted">{{ $t('pro.historyHelp') }}</p>
      <p v-if="error" role="alert" class="text-danger">{{ error }}</p>
      <template v-if="history && samples">
        <p class="text-xs text-muted">{{ $t('pro.historySummary',{ n:samples, minutes:history.step/60000 }) }}</p>
        <div class="grid gap-3 lg:grid-cols-2">
          <article v-for="(chart,i) in charts" :key="chart.key" class="min-w-0 rounded-xl border border-line bg-surface p-4">
            <header class="flex flex-wrap items-center gap-2">
              <h3 class="mr-auto font-semibold">{{ $t(chart.label) }}</h3>
              <span v-if="chart.peak" class="text-xs text-muted">{{ $t('pro.historyHigh') }} · {{ chart.peak }}</span>
            </header>
            <template v-if="chart.dots.length">
              <div class="mt-2 flex items-baseline gap-2 tabular-nums">
                <b class="text-xl">{{ chart.latest }}</b>
                <span class="text-xs text-muted">{{ $t('pro.historyLast') }} · {{ time.format(chart.dots[chart.dots.length - 1].at) }}</span>
              </div>
              <svg viewBox="0 0 400 90" preserveAspectRatio="none" class="my-2 h-24 w-full" :class="i%2 ? 'text-accent-alt' : 'text-accent'" role="img" :aria-label="$t(chart.label)">
                <path d="M0 5H400 M0 45H400 M0 85H400" stroke="currentColor" opacity="0.18" stroke-dasharray="3 3" />
                <path :d="chart.path" stroke="currentColor" stroke-width="1.6" fill="none" vector-effect="non-scaling-stroke" />
                <circle v-for="d in chart.dots" :key="d.at" :cx="d.x" :cy="d.y" r="1.9" fill="currentColor" stroke="transparent" stroke-width="5"><title>{{ time.format(d.at) }} · {{ d.label }}</title></circle>
              </svg>
              <div class="flex justify-between text-xs text-muted"><span>{{ time.format(history.start) }}</span><span>{{ time.format(history.end) }}</span></div>
            </template>
            <div v-else class="grid h-32 place-items-center text-muted">{{ $t('pro.missing') }}</div>
          </article>
        </div>
      </template>
      <p v-else-if="history" class="py-14 text-center text-muted">{{ $t('pro.historyNone') }}</p>
    </div>
    <AppDialog v-model:open="confirm" :title="$t('pro.historyClear')" :description="$t('pro.historyWarn')" width="420px">
      <template #footer>
        <button class="q-btn" @click="confirm = false">{{ $t('common.cancel') }}</button>
        <button class="q-btn bg-danger! text-white!" @click="load('clear')">{{ $t('pro.clear') }}</button>
      </template>
    </AppDialog>
  </section>
</template>
