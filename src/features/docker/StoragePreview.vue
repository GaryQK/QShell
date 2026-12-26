<script setup lang="ts">
import { dateTime } from "@/lib/dates";
import { computed, onMounted, ref, shallowRef } from "vue";
import { Box, HardDrive, Layers, Package, RefreshCw } from "@lucide/vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import type { DockerUsage, UsagePart } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { errorText } from "@/stores/toasts";
import { useDockerReports } from "./useDockerReports";

const props = defineProps<{ target: string; host: string }>();
const emit = defineEmits<{ close: [] }>();
const reports = useDockerReports(props.target);
const icons = { images: Layers, containers: Box, volumes: HardDrive, cache: Package };
const parts = Object.keys(icons) as UsagePart[];
const report = shallowRef<DockerUsage>();
const active = ref<UsagePart>("images");
const timestamp = ref("");
const failure = ref("");
const loading = ref(false);
const search = ref("");
const count = ref(100);
const sections = computed(() => parts.map(key => {
  const data = report.value?.[key];
  const known = data?.rows.filter(r => r.bytes !== null) ?? [];
  const bytes = known.reduce((sum, r) => sum + r.bytes!, 0);
  const missing = (data?.rows.length ?? 0) - known.length;
  const partial = missing > 0 || !!data?.uncertain;
  const size = !data || (!known.length && partial) ? "—" : formatBytes(bytes) + (partial ? " + ?" : "");
  return { key, data, missing, size };
}));
const current = computed(() => sections.value.find(s => s.key === active.value)!);
const rows = computed(() => {
  const q = search.value.trim().toLowerCase();
  return (current.value.data?.rows ?? []).filter(r => (r.id + " " + (r.label ?? "")).toLowerCase().includes(q))
    .sort((a,b) => (b.bytes ?? -1) - (a.bytes ?? -1));
});
function select(key: UsagePart) {
  active.value = key;
  search.value = "";
  count.value = 100;
}
async function refresh() {
  if (loading.value) return;
  const epoch = reports.generation;
  loading.value = true;
  report.value = undefined;
  timestamp.value = failure.value = "";
  try {
    const result = await reports.read({kind: "usage"});
    if (epoch !== reports.generation) return;
    report.value = result;
    select(result[active.value] ? active.value : parts.find(key => !!result[key]) ?? "images");
    timestamp.value = dateTime.format(Date.now());
  } catch (e) { failure.value = errorText(e); }
  finally { loading.value = false; }
}
onMounted(refresh);
</script>
<template>
  <AppDialog :open="true" width="840px" :title="$t('pro.storagePreview') + ' · ' + host" :description="$t('pro.storagePreviewHint')" @update:open="emit('close')">
    <p v-if="loading" class="py-10 text-center text-accent">{{ $t('pro.readUsage') }}</p>
    <p v-else-if="failure" class="break-words text-danger">{{ failure }}</p>
    <div v-else-if="report" class="space-y-4">
      <div class="grid grid-cols-2 gap-2 md:grid-cols-4">
        <button v-for="s in sections" :key="s.key" :disabled="!s.data" :aria-pressed="s.key === active" :aria-label="$t('pro.usage_' + s.key)"
          class="q-card space-y-1 p-3 text-left hover:bg-hover aria-pressed:border-accent! disabled:opacity-50" @click="select(s.key)">
          <span class="flex items-center gap-2 text-xs"><component :is="icons[s.key]" :size="15" class="text-accent" />{{ $t('pro.usage_' + s.key) }}</span>
          <strong class="block text-lg tabular-nums">{{ s.size }}</strong>
          <span class="text-xs text-muted">{{ s.data ? $t('pro.usageCount', {count: s.data.rows.length, total: s.data.total}) : $t('pro.usageUnavailable') }}</span>
        </button>
      </div>
      <p class="rounded-lg bg-hover p-3 text-xs leading-relaxed" :class="active === 'volumes' ? 'text-warning' : 'text-muted'">{{ $t('pro.usageHint_' + active) }}</p>
      <p v-if="current.data?.uncertain || current.missing" class="text-xs text-warning">{{ $t('pro.usageOmitted', {unknown:current.data?.uncertain, size:current.missing}) }}</p>
      <input v-model="search" class="q-input" type="search" :placeholder="$t('ops.filter')" :aria-label="$t('ops.filter')" @input="count = 100" />
      <ul class="divide-y divide-line" data-selectable>
        <li v-for="item in rows.slice(0,count)" :key="item.id" class="flex items-center gap-4 py-2">
          <div class="min-w-0 flex-1 break-all"><p v-if="item.label">{{ item.label }}</p><code v-if="item.label !== item.id" class="text-xs text-muted">{{ item.id }}</code></div>
          <strong class="text-sm tabular-nums">{{ item.bytes === null ? '—' : formatBytes(item.bytes) }}</strong>
        </li>
      </ul>
      <p v-if="!rows.length" class="text-center text-muted">{{ $t('pro.usageEmpty') }}</p>
      <button v-else-if="rows.length > count" class="q-btn" @click="count += 100">{{ $t('pro.moreUsage') }}</button>
    </div>
    <template #footer>
      <span class="mr-auto self-center text-xs text-muted">{{ timestamp }}</span>
      <button class="q-btn" :disabled="loading" @click="refresh"><RefreshCw :size="15" />{{ $t('files.refresh') }}</button>
      <button class="q-btn" @click="emit('close')">{{ $t('window.close') }}</button>
    </template>
  </AppDialog>
</template>
