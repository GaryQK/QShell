<script setup lang="ts">
import { clock } from "@/lib/dates";
import { computed, onBeforeUnmount, ref } from "vue";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { useI18n } from "vue-i18n";
import { Boxes, LoaderCircle, ShieldCheck } from "@lucide/vue";
import { api, type NasInventory, type NasStorage } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { useUiStore } from "@/stores/ui";
import { useSudoStore } from "@/stores/sudo";
import { errorText, useToastStore } from "@/stores/toasts";

const props = defineProps<{ target: string; arrays?: NasStorage["arrays"] }>();
function links(names?: string[]) {
  return names?.map(name => ({ name, array: props.arrays?.find(a => a.name === name) }));
}
const ui = useUiStore();
const sudo = useSudoStore();
const snapshot = ref<NasInventory>();
const { t } = useI18n();
const toast = useToastStore();
const sources = ["lvm", "pvs", "smb", "packages", "units"] as const;
const probes = computed(() => sources.map(key => ({ key, state: snapshot.value?.sources[key] ?? "unknown" })));
const admin = ref(false);
// Never serialize the full inventory: share names, paths and package IDs can
// identify the server. The summary includes only fixed probe labels and counts.
async function copySummary() {
  const report = snapshot.value;
  if (!report || disposed) return;
  const text = ["QShell DSM · " + (admin.value ? "admin" : "user"),
    ...probes.value.map(({ key, state }) => key + ": " + state),
    "groups: " + report.groups.length, "shares: " + report.shares.length,
    "packageCount: " + Object.keys(report.packages).length,
    "truncated: " + report.truncated,
  ].join("\n");
  try { await writeText(text); toast.success(t("pro.nasCopied")); }
  catch (e) { toast.error(e); }
}
const busy = ref(false);
const error = ref("");
const at = ref("");
let disposed = false;
onBeforeUnmount(() => { disposed = true; snapshot.value = undefined; });
async function inspect(elevated: boolean) {
  if (busy.value) return;
  const host = props.target;
  busy.value = true;
  error.value = "";
  snapshot.value = undefined;
  ui.jobs++;
  try {
    const read = () => disposed || host !== props.target ? Promise.resolve(undefined) : api.inventory(host, elevated);
    const result = await (elevated ? sudo.run(host, read) : read());
    if (!disposed && host === props.target && result) {
      admin.value = elevated;
      snapshot.value = result;
      at.value = clock.format(Date.now());
    }
  } catch (e) { error.value = errorText(e); }
  finally { ui.jobs--; busy.value = false; }
}
</script>
<template>
  <section class="space-y-3 border-t border-line pt-4">
    <header class="flex flex-wrap items-center gap-2">
      <h4 class="mr-auto flex items-center gap-2 font-medium"><Boxes :size="16" class="text-accent" />{{ $t('pro.inventory') }}</h4>
      <button class="q-btn" :disabled="busy" @click="inspect(false)"><LoaderCircle v-if="busy" class="animate-spin" :size="14" />{{ $t('pro.inventoryRead') }}</button>
      <button class="q-btn" :disabled="busy" @click="inspect(true)"><ShieldCheck :size="14" />{{ $t('pro.driveAdmin') }}</button>
    </header>
    <p class="text-xs leading-relaxed text-muted">{{ $t('pro.inventoryHint') }}</p>
    <p v-if="error" role="alert" class="text-danger">{{ error }}</p>
    <template v-if="snapshot">
      <p class="text-xs text-muted">{{ $t('pro.driveAt', { time: at }) }} <span v-if="snapshot.truncated" class="text-warning">{{ $t('pro.inventoryCap') }}</span></p>
      <div class="space-y-2 rounded-xl bg-hover/60 p-3 text-xs">
        <header class="flex flex-wrap items-center justify-between gap-2">
          <b>{{ $t('pro.nasProbes') }} · {{ $t(admin ? 'pro.nasAdmin' : 'pro.nasUser') }}</b>
          <button class="font-medium text-accent hover:underline" :title="$t('pro.nasCopyHint')" @click="copySummary">{{ $t('pro.nasCopy') }}</button>
        </header>
        <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-5">
          <div v-for="probe in probes" :key="probe.key" class="flex items-center justify-between gap-2 rounded-lg bg-surface px-2 py-2">
            <span>{{ $t('pro.nasSource_'+probe.key) }}</span>
            <span :class="probe.state === 'ok' ? 'text-success' : probe.state === 'unknown' ? 'text-muted' : 'text-warning'">{{ $t('pro.nasProbe_'+probe.state) }}</span>
          </div>
        </div>
        <p class="leading-relaxed text-muted">{{ $t('pro.nasProbeHint') }}</p>
      </div>
      <h5 class="text-xs font-semibold">{{ $t('pro.volumeGroups') }}</h5>
      <div v-if="snapshot.groups.length" class="grid gap-2 sm:grid-cols-2">
        <div v-for="group in snapshot.groups" :key="group.name" class="rounded-xl border border-line p-3 text-xs tabular-nums">
          <div class="flex justify-between gap-2"><b class="break-all">{{ group.name }}</b>{{ formatBytes(group.total) }}</div>
          <div class="my-2 h-1.5 overflow-hidden rounded-full bg-hover"><div class="h-full bg-accent" :style="{ width: (1 - group.free / group.total) * 100 + '%' }" /></div>
          {{ $t('pro.unallocated') }} {{ formatBytes(group.free) }}
          <div v-for="{ name, array } in links(group.arrays)" :key="name" class="mt-2 flex flex-wrap gap-2 border-t border-line pt-2">
            <code>↳ /dev/{{ name }}</code>
            <template v-if="array">
                <span>{{ array.level.toUpperCase() }}</span>
                <span v-if="array.operation" class="text-accent">{{ $t('pro.raidOp.' + array.operation) }} {{ array.progress == null ? '' : array.progress + '%' }}</span>
                <b class="ml-auto" :class="['degraded','inactive'].includes(array.state) ? 'text-danger' : array.state === 'online' ? 'text-success' : 'text-muted'">{{ $t('pro.raidState.' + array.state) }}</b>
            </template>
            <span v-else class="text-muted">{{ $t('pro.raidState.unknown') }}</span>
          </div>
          <p v-if="!group.arrays?.length" class="mt-2 text-muted">{{ $t('pro.nasUnmapped') }}</p>
        </div>
      </div>
      <p v-else class="text-xs text-muted">{{ $t('pro.inventoryMissing') }}</p>
      <div class="grid gap-3 md:grid-cols-2">
        <div class="min-w-0 space-y-2">
          <h5 class="text-xs font-semibold">{{ $t('pro.nasShares') }} <span v-if="snapshot.shares.length">· {{ snapshot.shares.length }}</span></h5>
          <div v-if="snapshot.shares.length" class="max-h-52 divide-y divide-line overflow-y-auto rounded-xl border border-line px-3 text-xs">
            <div v-for="share in snapshot.shares" :key="share.name" class="break-all py-2"><b>{{ share.name }}</b><code class="block text-muted">{{ share.path }}</code></div>
          </div>
          <p v-else class="text-xs text-muted">{{ $t('pro.inventoryMissing') }}</p>
        </div>
        <div class="min-w-0 space-y-2">
          <h5 class="text-xs font-semibold">{{ $t('pro.nasPackages') }} <span v-if="Object.keys(snapshot.packages).length">· {{ Object.keys(snapshot.packages).length }}</span></h5>
          <div v-if="Object.keys(snapshot.packages).length" class="max-h-52 divide-y divide-line overflow-y-auto rounded-xl border border-line px-3 text-xs">
            <div v-for="(state, name) in snapshot.packages" :key="name" class="flex items-center justify-between gap-2 py-2">
              <span class="break-all">{{ name }}</span><b class="shrink-0" :class="state === 'active' ? 'text-success' : state === 'failed' ? 'text-danger' : 'text-muted'">{{ $t('pro.pkg_'+state) }}</b>
            </div>
          </div>
          <p v-else class="text-xs text-muted">{{ $t('pro.inventoryMissing') }}</p>
        </div>
      </div>
    </template>
  </section>
</template>
