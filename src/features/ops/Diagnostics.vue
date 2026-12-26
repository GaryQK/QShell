<script setup lang="ts">
import { dateTime } from "@/lib/dates";
import { computed, ref, onMounted, onBeforeUnmount, watch } from "vue";
import { useNasHealthStore } from "@/stores/nasHealth";
import { useUiStore } from "@/stores/ui";
import NasInventory from "./NasInventory.vue";
import { useDataStore } from "@/stores/data";
import DriveHealth from "./DriveHealth.vue";
import { HardDrive, Layers, RotateCw } from "@lucide/vue";
import { formatBytes } from "@/lib/format";
import { api } from "@/lib/api";
import { errorText } from "@/stores/toasts";
const data = useDataStore();
const health = useNasHealthStore();
const ui = useUiStore();
const props = defineProps<{target: string}>();
const report = ref<Awaited<ReturnType<typeof api.diagnose>>>();
const loading = ref(false);
const error = ref("");
const probes = { ssh: "SSH", shell: "Shell", metrics: "/proc/stat", docker: "Docker CLI", compose: "Compose", sudo: "sudo", crontab: "crontab", systemd: "systemd", dsm: "Synology DSM", scheduler: "synoschedtask" };
const auto = ref(false);
const readAt = ref("");
const session = computed(() => health.capture(props.target));
const active = computed(() => health.alarms.filter(a => a.host === props.target).length);
let disposed = false;
watch(session, () => {
  report.value = undefined;
  auto.value = false;
  error.value = "";
}, { flush: "sync" });
async function inspect(storageOnly = false) {
  const scope = session.value;
  const host = props.target;
  const valid = () => !disposed && host === props.target && data.vault?.unlocked !== false && (!scope || health.valid(scope));
  if (!valid() || loading.value || (storageOnly && (!scope || !report.value?.checks.dsm))) return;
  loading.value = true;
  try {
    if (storageOnly && scope) {
      const nas = await api.nasStorage(host, scope.target);
      if (!valid() || !report.value) return;
      report.value.nas = nas;
    } else {
      const result = await api.diagnose(host);
      if (!valid()) return;
      report.value = result;
      if (!result.checks.dsm) auto.value = false;
    }
    if (scope) health.storage(scope, report.value.checks.dsm ? report.value.nas : undefined);
    readAt.value = dateTime.format(Date.now());
    error.value = "";
  } catch (e) {
    if (!valid()) return;
    if (scope) health.storage(scope);
    error.value = errorText(e);
  } finally { loading.value = false; }
}
watch(auto, (enabled, _, cleanup) => {
  if (!enabled) return;
  const timer = window.setInterval(() => {
    if (!ui.hidden && !document.hidden && ui.view === "ops" && data.vault?.unlocked) void inspect(true);
  }, 60_000);
  cleanup(() => window.clearInterval(timer));
});
onMounted(() => inspect());
onBeforeUnmount(() => { disposed = true; });
</script>
<template>
  <section class="mx-auto w-full max-w-4xl space-y-4 overflow-auto p-5" data-selectable>
    <header class="flex items-center justify-between"><h2 class="font-semibold">{{ $t('pro.diagnostics') }}</h2>
      <button class="q-btn" :disabled="loading" @click="inspect()"><RotateCw :size="14" :class="{'animate-spin':loading}" />{{ $t('files.refresh') }}</button>
    </header>
    <p class="text-sm text-muted">{{ $t('pro.probeHint') }}</p>
    <p v-if="error" class="text-danger">{{ error }}</p>
    <template v-if="report">
      <p v-if="!report.checks.shell" class="text-warning">{{ $t('pro.probeFailed') }}</p>
      <div class="grid gap-2 lg:grid-cols-2">
        <div v-for="(label,key) in probes" :key="key" class="q-card flex justify-between p-3">{{ label }}
          <span :class="report.checks[key] ? 'text-success' : 'text-muted'">{{ $t(report.checks[key] ? 'pro.available' : 'pro.missing') }}</span>
        </div>
      </div>
      <div class="q-card flex justify-between gap-4 p-3">SFTP (/)
        <span :class="report.sftp === 'ok' ? 'text-success' : 'text-warning'">{{ report.sftp === 'ok' ? $t('pro.available') : errorText({code: report.sftp, message: 'SFTP'}) }}</span>
      </div>
      <div v-if="report.checks.dsm" class="q-card space-y-4 p-4">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <h3 class="flex items-center gap-2 font-semibold"><HardDrive :size="18" class="text-accent" />Synology · {{ report.nas.model || 'NAS' }}</h3>
          <span class="rounded-md bg-hover px-2 py-1 font-mono text-xs">DSM {{ report.nas.version || '—' }}<template v-if="report.nas.build">-{{ report.nas.build }}</template></span>
        </div>
        <div class="space-y-2 rounded-xl bg-hover/60 p-3 text-xs">
          <div class="flex flex-wrap items-center gap-3">
            <span class="mr-auto text-muted">{{ $t('pro.driveAt', { time: readAt }) }}</span>
            <template v-if="session">
              <label class="flex items-center gap-1.5"><input v-model="auto" type="checkbox" />{{ $t('pro.nasAuto') }}</label>
              <button class="q-btn" :disabled="loading" @click="inspect(true)"><RotateCw :size="13" />{{ $t('pro.nasRefresh') }}</button>
              <button class="q-btn" :class="{ 'text-danger': active }" @click="ui.showBoard = true">{{ $t('pro.alertCenter') }} · {{ active }}</button>
            </template>
          </div>
          <p v-if="session" class="leading-relaxed text-muted">{{ $t('pro.nasAutoHint') }}</p>
          <p v-if="error" class="text-warning">{{ $t('pro.nasStale') }}</p>
          <p v-else-if="report.nas.raidReadable === false" class="text-warning">{{ $t('pro.nasRaidUnknown') }}</p>
        </div>
        <div v-if="report.nas.volumes.length" class="grid gap-3 sm:grid-cols-2">
          <div v-for="volume in report.nas.volumes" :key="volume.mount" class="rounded-xl border border-line p-3">
            <div class="flex justify-between font-medium tabular-nums">
              <span>{{ volume.mount }}</span>
              <span :class="volume.percent >= 95 ? 'text-danger' : volume.percent >= 85 ? 'text-warning' : 'text-accent'">{{ volume.percent }}%</span>
            </div>
            <div class="my-2 h-1.5 overflow-hidden rounded-full bg-hover" role="meter" :aria-label="volume.mount" :aria-valuenow="volume.percent" aria-valuemin="0" aria-valuemax="100">
              <div class="h-full rounded-full" :class="volume.percent >= 95 ? 'bg-danger' : volume.percent >= 85 ? 'bg-warning' : 'bg-accent'" :style="{ width: volume.percent + '%' }" />
            </div>
            <div class="flex flex-wrap justify-between gap-1 text-xs text-muted tabular-nums">
              <span>{{ formatBytes(volume.used) }} / {{ formatBytes(volume.total) }}</span>
              <span>{{ $t('pro.storageFree') }} {{ formatBytes(volume.free) }}</span>
            </div>
          </div>
        </div>
        <p v-else class="text-xs text-muted">{{ $t('pro.noVolume') }}</p>
        <h4 class="flex items-center gap-2 font-medium"><Layers :size="15" />{{ $t('pro.raidTitle') }}</h4>
        <div v-if="report.nas.arrays.length" class="divide-y divide-line">
          <div v-for="array in report.nas.arrays" :key="array.name" class="flex flex-wrap items-center gap-3 py-2 text-xs">
            <span class="min-w-24 font-mono">{{ array.name }} · {{ array.level.toUpperCase() || '—' }}</span>
            <span class="flex flex-wrap gap-0.5" :title="array.members" :aria-label="array.members">
              <span v-for="(member,index) in array.members" :key="index" class="h-3 w-2 rounded-xs" :class="member === 'U' ? 'bg-success' : 'bg-danger'" />
            </span>
            <span v-if="array.members" class="tabular-nums text-muted">{{ array.members.replaceAll('_','').length }}/{{ array.members.length }}</span>
            <span v-if="array.operation" class="text-accent">{{ $t('pro.raidOp.'+array.operation) }} <template v-if="array.progress !== null">{{ array.progress }}%</template></span>
            <strong class="ml-auto" :class="array.state === 'online' ? 'text-success' : ['degraded','inactive'].includes(array.state) ? 'text-danger' : 'text-muted'">{{ $t('pro.raidState.'+array.state) }}</strong>
          </div>
        </div>
        <p class="text-xs leading-relaxed text-muted">{{ $t(report.nas.arrays.length ? 'pro.raidNote' : 'pro.noRaid') }}</p>
        <NasInventory v-if="data.vault?.unlocked" :target="target" :arrays="!error && report.nas.raidReadable ? report.nas.arrays : []" />
        <DriveHealth :target="target" />
      </div>
    </template>
  </section>
</template>
