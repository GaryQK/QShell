<script setup lang="ts">
import { ArrowDownToLine, ChevronDown, ChevronUp, Download, RefreshCw } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { save } from "@tauri-apps/plugin-dialog";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api } from "@/lib/api";
import type { Container } from "@/lib/docker";
import LogPicker from "./LogPicker.vue";
import { useDockerReports } from "./useDockerReports";
import { clipLog, filterLogs, HIGHLIGHT_LIMIT, levels, LOG_CAPACITY, logDecoder, taggedLines, type LogSource, type Level } from "@/lib/dockerLogs";
import { useDataStore } from "@/stores/data";
import { errorText, useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

const props = defineProps<{ host: string; title: string; container?: string; candidates?: Container[]; text?: string }>();
const emit = defineEmits<{ close: [] }>();
const data = useDataStore();
const ui = useUiStore();
const toasts = useToastStore();
const reports = useDockerReports(props.host);
const sources = ref<LogSource[]>(props.container ? [{ id: props.container, name: props.title }] : []);
const merged = computed(() => sources.value.length > 1);
const source = ref("");
const box = ref<HTMLElement>();
const tail = ref(500);
const timestamps = ref(false);
const level = ref<Level>("all");
const query = ref("");
const exactCase = ref(false);
const frozen = ref<string>();
const buffer = ref(props.text ?? "");
const limited = ref(false);
type Subscription = LogSource & { stream?: string; error?: string; status: "connecting" | "live" | "ended" };
const subscriptions = ref<Subscription[]>([]);
const live = computed(() => subscriptions.value.some(s => s.status === "live"));
const saving = ref(false);
const current = ref(-1);
const follow = ref(true);
const results = computed(() => filterLogs(frozen.value ?? buffer.value, query.value, level.value, exactCase.value, merged.value ? source.value : undefined));
const highlights = computed(() => Math.min(results.value.hits, HIGHLIGHT_LIMIT));
watch([query, level, exactCase, source], () => { current.value = -1; });
function latest() {
  current.value = -1;
  follow.value = true;
  if (box.value) box.value.scrollTop = box.value.scrollHeight;
}
function scroll() {
  const el = box.value;
  if (el) follow.value = el.scrollHeight - el.clientHeight - el.scrollTop < 32;
}
function jump(delta: number) {
  const count = highlights.value;
  if (!count) return;
  current.value = current.value < 0 ? (delta > 0 ? 0 : count-1) : (current.value + delta + count) % count;
  follow.value = false;
  box.value?.querySelectorAll("mark")[current.value]?.scrollIntoView({ block: "center" });
}
watch(results, async result => {
  if (current.value >= result.hits) current.value = -1;
  if (!follow.value || frozen.value !== undefined) return;
  await nextTick();
  if (follow.value) latest();
});

let closed = false;
let pending = "";
let overflow = false;
let timer: ReturnType<typeof setTimeout> | undefined;
function cancel() {
  reports.cancel();
  for (const s of subscriptions.value) {
    if (s.stream) void api.stopMonitor(s.stream).catch(() => {});
  }
  subscriptions.value = [];
  clearTimeout(timer);
  timer = undefined;
  pending = "";
  overflow = false;
}
function flush() {
  clearTimeout(timer);
  timer = undefined;
  if (!pending) return;
  const text = overflow ? pending : buffer.value + pending;
  pending = "";
  if (overflow || text.length > LOG_CAPACITY) limited.value = true;
  overflow = false;
  buffer.value = clipLog(text);
}
function begin(selection: LogSource[]) {
  timestamps.value = selection.length > 1;
  sources.value = selection;
}
function start() {
  if (!sources.value.length || closed || !data.vault?.unlocked) return;
  cancel();
  frozen.value = undefined;
  buffer.value = "";
  limited.value = false;
  follow.value = true;
  current.value = -1;
  subscriptions.value = sources.value.map(s => ({ ...s, status: "connecting" }));
  for (const s of subscriptions.value) void subscribe(s);
}
async function subscribe(s: Subscription) {
  const generation = reports.generation;
  const active = () => generation === reports.generation && s.status !== "ended";
  const decode = logDecoder();
  const tag = merged.value ? taggedLines(s.name) : undefined;
  function receive(bytes?: Uint8Array) {
    if (!active()) return;
    const text = decode(bytes);
    const tagged = tag?.(text, bytes === undefined);
    if (tagged?.clipped) limited.value = true;
    pending += tagged?.output ?? text;
    if (pending.length > LOG_CAPACITY) { overflow = true; pending = clipLog(pending); }
    // Share one redraw timer, never decoder state, between containers.
    if (pending) timer ??= setTimeout(flush, 120);
  }
  try {
    const tty = await reports.read({ kind: "logTty", container: s.id });
    if (!active()) return;
    const url = "/containers/" + s.id + "/logs?stdout=1&stderr=1&follow=1&tail=" + tail.value + "&timestamps=" + Number(timestamps.value);
    s.stream = "docker-log:" + crypto.randomUUID();
    s.status = "live";
    await api.dockerStream(s.stream, props.host, "GET", url, !tty, receive, reports.expected);
  } catch (e) {
    if (active()) s.error = errorText(e);
  } finally {
    if (active()) {
      receive();
      flush();
      s.status = "ended";
      s.stream = undefined;
    }
  }
}
function pause() {
  if (frozen.value === undefined) frozen.value = buffer.value;
  else { frozen.value = undefined; follow.value = true; void nextTick(latest); }
}
async function exportLog() {
  if (saving.value || !results.value.text || closed || !data.vault?.unlocked) return;
  const snapshot = results.value.text;
  saving.value = true;
  try {
    const path = await save({ defaultPath: "qshell-docker.log" });
    if (path && !closed && data.vault?.unlocked) await api.saveTextFile(path, snapshot);
  } catch (e) { if (!closed) toasts.error(e); }
  finally { saving.value = false; }
}
onMounted(start);
watch([sources, tail, timestamps], start);
onBeforeUnmount(() => { closed = true; cancel(); });
</script>

<template>
  <AppDialog :open="true" width="1040px" :title="candidates && sources.length === 1 ? sources[0].name : title" @update:open="emit('close')">
    <LogPicker v-if="candidates && !sources.length" :candidates="candidates" @start="begin" />
    <template v-else>
      <div v-if="merged" class="mb-3 space-y-2">
        <div class="flex flex-wrap items-center gap-1.5">
          <button class="seg aria-pressed:bg-accent/15! aria-pressed:text-accent!" :aria-pressed="!source" @click="source = ''">{{ $t('pro.logAll') }}</button>
          <button v-for="s in subscriptions" :key="s.id" class="seg max-w-52 aria-pressed:bg-accent/15! aria-pressed:text-accent!" :aria-pressed="source === s.name" :title="s.name + ' · ' + s.id" @click="source = s.name">
            <span class="size-2 shrink-0 rounded-full" :class="s.error ? 'bg-danger' : s.status === 'live' ? 'bg-success' : s.status === 'connecting' ? 'bg-warning' : 'bg-muted'" />
            <span class="truncate">{{ s.name }}</span>
            <span v-if="s.status !== 'live'" class="text-xs text-muted">{{ $t(s.status === 'connecting' ? 'pro.logWaiting' : 'pro.logEnded') }}</span>
          </button>
        </div>
        <p class="text-xs text-muted">{{ $t('pro.logOrder') }}</p>
      </div>
      <div class="mb-2 flex flex-wrap items-center gap-2">
        <input v-model="query" class="q-input min-w-32 flex-1" type="search" :aria-label="$t('ops.filter')" :placeholder="$t('ops.filter')" @keydown.enter.prevent="jump($event.shiftKey ? -1 : 1)" />
        <button class="q-btn aria-pressed:text-accent!" :aria-pressed="exactCase" :title="$t('pro.matchCase')" @click="exactCase = !exactCase">Aa</button>
        <button class="icon-btn" :disabled="!highlights" :title="$t('pro.logPrev')" @click="jump(-1)"><ChevronUp :size="16" /></button>
        <button class="icon-btn" :disabled="!highlights" :title="$t('pro.logNext')" @click="jump(1)"><ChevronDown :size="16" /></button>
        <select v-model="level" class="q-input w-36!" :aria-label="$t('pro.logLevel')" :title="$t('pro.logLevelHint')">
          <option value="all">{{ $t('pro.allLevels') }}</option><option v-for="l in levels" :key="l" :value="l">{{ l.toUpperCase() }}</option>
        </select>
        <button v-if="!ui.info.mobile" class="q-btn" :disabled="!results.text || saving" :title="$t('pro.logSensitive')" @click="exportLog"><Download :size="15" />{{ $t('pro.exportLog') }}</button>
      </div>
      <div v-if="sources.length" class="mb-2 flex flex-wrap items-center gap-2 text-xs">
        <select v-model="tail" :aria-label="$t('pro.lines')" class="q-input w-24!"><option v-for="n in [100,500,2000,5000]" :key="n" :value="n">{{ n }}</option></select>
        <label><input v-model="timestamps" type="checkbox" /> {{ $t('pro.stamp') }}</label>
        <button class="q-btn" @click="pause">{{ $t(frozen === undefined ? 'pro.pause' : 'pro.continueLog') }}</button>
        <button class="q-btn" :disabled="frozen !== undefined" @click="latest"><ArrowDownToLine :size="14" />{{ $t('pro.logLatest') }}</button>
        <span class="ml-auto" :class="live ? 'text-success' : 'text-muted'">{{ live ? '● LIVE' : $t('metrics.idle') }}</span>
        <button class="icon-btn" :title="$t('files.refresh')" @click="start"><RefreshCw :size="14" /></button>
      </div>
      <template v-for="s in subscriptions" :key="s.id">
        <p v-if="s.error" role="alert" class="mb-2 break-all text-danger">{{ s.name }} · {{ s.error }}</p>
      </template>
      <p class="mb-2 flex flex-wrap gap-3 text-xs text-muted tabular-nums">
        <span>{{ $t('pro.logCount', { n: results.shown, total: results.total }) }}</span>
        <span v-if="query.trim()">{{ $t('pro.logHits',{ n:results.hits }) }} <template v-if="current >= 0">· {{ current+1 }} / {{ highlights }}</template></span>
        <span v-if="results.hits > HIGHLIGHT_LIMIT">{{ $t('pro.logHighlightLimit',{ n:HIGHLIGHT_LIMIT }) }}</span>
        <span v-if="limited" class="text-warning">{{ $t('pro.logCapped') }}</span>
      </p>
      <pre ref="box" class="h-[54vh] overflow-auto rounded-xl border border-line bg-terminal p-4 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap break-all" data-selectable @scroll="scroll"><template v-for="(piece,i) in results.parts" :key="i"><mark v-if="i%2" :class="i === current*2+1 ? 'bg-warning text-black' : 'bg-warning/35 text-warning'">{{ piece }}</mark><span v-else>{{ piece }}</span></template></pre>
    </template>
  </AppDialog>
</template>
