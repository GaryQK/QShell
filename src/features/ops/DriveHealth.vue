<script setup lang="ts">
import { clock } from "@/lib/dates";
import { computed, onBeforeUnmount, ref } from "vue";
import Sparkline from "@/components/Sparkline.vue";
import { useDataStore } from "@/stores/data";
import { useNasHealthStore } from "@/stores/nasHealth";
import { HeartPulse, LoaderCircle, ShieldCheck, Thermometer } from "@lucide/vue";
import { api, type Drive, type DriveSnapshot } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { useSudoStore } from "@/stores/sudo";
import { useUiStore } from "@/stores/ui";
import { errorText } from "@/stores/toasts";

const props = defineProps<{ target: string }>();
const ui = useUiStore();
const sudo = useSudoStore();
const busy = ref(false);
const failure = ref("");
const snapshot = ref<DriveSnapshot>();
const readAt = ref("");
const data = useDataStore();
const health = useNasHealthStore();
const session = health.capture(props.target);
const localLimit = ref(55);
const threshold = computed({
  get: () => session?.limit ?? localLimit.value,
  set: (n: number) => { if (session) health.setLimit(session, n); else localLimit.value = n; },
});
const cards = computed(() => snapshot.value?.drives.map(d => {
  const track = session?.tracks.get(d.name);
  return { d, temperatures: track?.current ? track.temperatures : [], increases: track?.current ? track.increases : {} };
}));
let disposed = false;
onBeforeUnmount(() => { disposed = true; });
const counters = ["reallocated", "pending", "uncorrectable", "mediaErrors", "warning"] as const;
const hot = (drive: Drive) => drive.temperature != null && drive.temperature >= threshold.value;
const alerts = computed(() => snapshot.value?.drives.filter(d => hot(d) || d.health === "failed" || d.health === "warning").length ?? 0);
const colors: Record<Drive["health"], string> = {
  failed: "text-danger bg-danger/10", warning: "text-warning bg-warning/10", passed: "text-success bg-success/10",
  unknown: "text-muted bg-hover", standby: "text-muted bg-hover", denied: "text-warning bg-warning/10", timeout: "text-warning bg-warning/10",
};
// Never run SMART at mount, on a timer, or by automatic escalation. The
// administrator action can reuse this SSH session's verified login password.
async function inspect(elevated: boolean) {
  if (busy.value) return;
  const host = props.target;
  const valid = () => !disposed && host === props.target && data.vault?.unlocked !== false && (!session || health.valid(session));
  if (!valid()) return;
  busy.value = true;
  failure.value = "";
  ui.jobs++;
  try {
    const read = () => valid() ? api.drives(host, elevated) : Promise.resolve(undefined);
    const result = elevated ? await sudo.run(host, read) : await read();
    if (!result || !valid()) return;
    if (session) health.drives(session, result);
    snapshot.value = result;
    readAt.value = clock.format(Date.now());
  } catch (err) {
    if (!valid()) return;
    if (session) health.drives(session);
    snapshot.value = undefined;
    failure.value = errorText(err);
  } finally { busy.value = false; ui.jobs--; }
}
</script>
<template>
  <section class="space-y-3 border-t border-line pt-4">
    <header class="flex flex-wrap items-center gap-2">
      <h4 class="mr-auto flex items-center gap-2 font-medium"><HeartPulse :size="16" class="text-accent" />{{ $t('pro.driveTitle') }}</h4>
      <button class="q-btn" :disabled="busy" @click="inspect(false)"><LoaderCircle v-if="busy" class="animate-spin" :size="14" />{{ $t('pro.driveRead') }}</button>
      <button v-if="snapshot?.available" class="q-btn" :disabled="busy" @click="inspect(true)"><ShieldCheck :size="14" />{{ $t('pro.driveAdmin') }}</button>
    </header>
    <p class="text-xs leading-relaxed text-muted">{{ $t('pro.driveHint') }}</p>
    <p v-if="failure" role="alert" class="text-xs text-danger">{{ failure }}</p>
    <template v-if="snapshot">
      <div class="flex flex-wrap items-center gap-3 text-xs text-muted">
        <span class="mr-auto">{{ $t('pro.driveAt', { time: readAt }) }}</span>
        <label class="flex items-center gap-2">{{ $t('pro.driveLimit') }}
          <select v-model="threshold" class="rounded-md border border-line bg-surface px-2 py-1">
            <option v-for="n in [40,45,50,55,60,65,70,75,80]" :key="n" :value="n">{{ n }} °C</option>
          </select>
        </label>
      </div>
      <p v-if="!snapshot.available" class="text-xs text-warning">{{ $t('pro.driveMissing') }}</p>
      <p v-else-if="!snapshot.drives.length" class="text-xs text-muted">{{ $t('pro.driveEmpty') }}</p>
      <p v-if="snapshot.truncated" class="text-xs text-warning">{{ $t('pro.driveTruncated') }}</p>
      <p v-if="alerts" role="alert" class="rounded-lg bg-warning/10 px-3 py-2 text-xs text-warning">{{ $t('pro.driveAlerts', { n: alerts }) }}</p>
      <div class="grid gap-3 md:grid-cols-2">
        <article v-for="{ d, temperatures, increases } in cards" :key="d.name" class="space-y-3 rounded-xl border border-line p-3 text-xs tabular-nums">
          <div class="flex items-center gap-2">
            <div class="min-w-0 flex-1">
              <p class="truncate text-sm font-medium" :title="d.model">{{ d.model || d.name }}</p>
              <span class="font-mono text-muted">/dev/{{ d.name }} · {{ d.bytes ? formatBytes(d.bytes) : '—' }}</span>
            </div>
            <span class="rounded-md px-2 py-1 font-medium" :class="colors[d.health]">{{ $t('pro.driveState.' + d.health) }}</span>
          </div>
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="inline-flex items-center gap-1 font-medium" :class="hot(d) ? 'text-danger' : 'text-muted'"><Thermometer :size="15" />{{ d.temperature == null ? '—' : d.temperature + ' °C' }} <strong v-if="hot(d)">{{ $t('pro.driveHot') }}</strong></span>
            <span class="text-muted">{{ $t('pro.driveHours') }} · {{ d.hours == null ? '—' : d.hours.toLocaleString() + ' h' }}</span>
          </div>
          <div v-if="temperatures.length > 1" class="rounded-lg bg-hover/60 px-2 pt-2">
            <div class="flex justify-between text-muted">
              <span>{{ $t('pro.nasTrend', { n: temperatures.length }) }}</span>
              <span>{{ Math.min(...temperatures) }} – {{ Math.max(...temperatures) }} °C</span>
            </div>
            <Sparkline :class="hot(d) ? 'text-danger' : 'text-accent'" :values="temperatures" />
          </div>
          <dl class="space-y-1">
            <template v-for="key in counters" :key="key">
              <div v-if="d[key] != null" class="flex justify-between gap-2"><dt class="text-muted">{{ $t('pro.driveCounter.' + key) }}</dt><dd :class="d[key] ? 'font-semibold text-warning' : ''">{{ d[key] }} <span v-if="key !== 'warning' && increases[key]" class="text-danger" :title="$t('pro.nasDelta')">↑ +{{ increases[key] }}</span></dd></div>
            </template>
          </dl>
        </article>
      </div>
    </template>
  </section>
</template>
