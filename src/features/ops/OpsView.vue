<script setup lang="ts">
import { Activity, SquareTerminal, LayoutDashboard, History, ArrowLeftRight, CalendarClock, Cog, Cpu, FileText, Gauge, LoaderCircle, Pencil, Play, Plus, RotateCw, Search, Skull, Square, Trash2, X } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, reactive, ref, shallowRef, watch } from "vue";
import EmptyState from "@/components/EmptyState.vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import TargetSelect from "@/components/TargetSelect.vue";
import { api, type Process, type Schedules, type Service, type ServiceAction } from "@/lib/api";
import { editCrontab, parseCrontab, type CronJob } from "@/lib/cron";
import { formatBytes } from "@/lib/format";
import { useRowWindow } from "@/lib/useRowWindow";
import BatchCommands from "./BatchCommands.vue";
import MonitorBoard from "./MonitorBoard.vue";
import MetricHistory from "./MetricHistory.vue";
import { useDataStore } from "@/stores/data";
import MetricsPanel from "@/features/terminal/MetricsPanel.vue";
import Diagnostics from "./Diagnostics.vue";
import ForwardsTab from "./ForwardsTab.vue";
import { useSessionStore } from "@/stores/sessions";
import { useSudoStore } from "@/stores/sudo";
import { errorText, useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

const data = useDataStore();
type Tab = "batch" | "board" | "history" | "diagnostics" | "processes" | "services" | "schedules" | "forwards" | "metrics";
const ui = useUiStore();
const sessions = useSessionStore();
const sudo = useSudoStore();
const toasts = useToastStore();
const tabs = [{ id: "board", icon: LayoutDashboard }, { id: "batch", icon: SquareTerminal }, { id: "metrics", icon: Activity }, { id: "history", icon: History }, { id: "diagnostics", icon: Gauge }, { id: "processes", icon: Cpu }, { id: "services", icon: Cog }, { id: "schedules", icon: CalendarClock }, { id: "forwards", icon: ArrowLeftRight }] as const;

const target = ref("");
const forwards = ref<InstanceType<typeof ForwardsTab>>();
const tab = ref<Tab>("processes");
const multiHost = computed(() => tab.value === "board" || tab.value === "batch");
const query = ref("");
const loading = ref(false);
const error = ref("");
const processes = shallowRef<Process[]>([]);
const services = shallowRef<Service[]>([]);
const schedules = ref<Schedules | null>(null);
const sortBy = ref<"cpu" | "rss" | "pid">("cpu");
const doomed = ref<Process | null>(null);
const logs = ref<{ name: string; text: string } | null>(null);
const busyUnit = ref("");
const editing = ref<CronJob | "new" | null>(null);
const job = reactive({ schedule: "", command: "", enabled: true });

const hit = (...texts: string[]) => texts.join(" ").toLowerCase().includes(query.value.toLowerCase().trim());
const located = ref<number | null>(null);
watch(query, () => { if (query.value !== String(located.value)) located.value = null; });
const shownProcesses = computed(() =>
  processes.value
    .filter((p) => located.value === null ? hit(String(p.pid), p.user, p.command) : p.pid === located.value)
    .sort((a, b) => (sortBy.value === "pid" ? a.pid - b.pid : b[sortBy.value] - a[sortBy.value])),
);
const shownServices = computed(() => services.value.filter((s) => hit(s.name, s.description)));
const processList = useRowWindow(() => shownProcesses.value, 36);
const serviceList = useRowWindow(() => shownServices.value, 52);
const { rows: processRows, before: processBefore, after: processAfter } = processList;
const { rows: serviceRows, before: serviceBefore, after: serviceAfter } = serviceList;
watch([target, tab, query, sortBy], () => { processList.toTop(); serviceList.toTop(); }, { flush: "post" });
const jobs = computed(() => parseCrontab(schedules.value?.crontab ?? ""));

/** Failed first, then running. Aliases repeat other units. */
function sortServices(list: Service[]) {
  const rank = (s: Service) => (s.active === "failed" ? 0 : s.active === "active" ? 1 : 2);
  return list.filter((s) => s.startup !== "alias" && s.startup !== "masked").sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));
}

let request = 0;
async function load(quiet = false) {
  const current = ++request;
  if (!target.value || tab.value === "forwards" || tab.value === "metrics" || tab.value === "diagnostics" || tab.value === "history" || tab.value === "board" || tab.value === "batch") return;
  const on = target.value;
  const what = tab.value;
  if (!quiet) loading.value = true;
  try {
    const result = await { processes: api.processes, services: api.services, schedules: api.schedules }[what](on);
    if (current !== request) return;
    if (what === "processes") processes.value = result as Process[];
    else if (what === "services") services.value = sortServices(result as Service[]);
    else schedules.value = result as Schedules;
    error.value = "";
  } catch (e) {
    if (current === request) error.value = errorText(e);
  } finally {
    if (current === request) loading.value = false;
  }
}
watch([target, tab], ([now], [before]) => {
  if (now !== before) {
    processes.value = [];
    services.value = [];
    schedules.value = null;
  }
  error.value = "";
  loading.value = false;
  query.value = "";
  if (target.value && tab.value === "schedules") schedules.value = null;
  void load();
});
watch(() => sessions.items.map(s => s.target), (active) => {
  if (target.value.startsWith("quick:") && !active.includes(target.value)) target.value = "";
});
watch(() => ui.view, (view) => {
  if (view === "ops" && sessions.active?.status === "open") target.value = sessions.active.target;
  // This page loads on first use, after the link that opened it was set.
}, { immediate: true });
watch(() => ui.showBoard, show => {
  if (show) { tab.value = "board"; ui.showBoard = false; }
}, { immediate: true });
function detail(host: string, next: "metrics" | "history" | "diagnostics") {
  target.value = host;
  tab.value = next;
}
watch(() => ui.diagnoseTarget, id => {
  if (!id) return;
  ui.diagnoseTarget = "";
  target.value = id;
  tab.value = "diagnostics";
}, { immediate: true });
watch(() => ui.processLink, async (link) => {
  if (!link) return;
  ui.processLink = null;
  const reload = target.value === link.target && tab.value === "processes";
  target.value = link.target;
  tab.value = "processes";
  if (reload) void load();
  await nextTick();
  located.value = link.pid;
  query.value = String(link.pid);
}, { immediate: true });
const timer = setInterval(() => {
  if (ui.view === "ops" && tab.value === "processes" && !error.value && !ui.hidden && !document.hidden && !loading.value) void load(true);
}, 4000);
onBeforeUnmount(() => clearInterval(timer));

async function act(action: () => Promise<unknown>) {
  try {
    await sudo.run(target.value, action);
  } catch (e) {
    toasts.error(e);
  }
  await load(true);
}

async function end(force: boolean) {
  const pid = doomed.value!.pid;
  doomed.value = null;
  await act(() => api.killProcess(target.value, pid, force));
}

async function control(service: Service, action: ServiceAction) {
  busyUnit.value = service.name;
  await act(() => api.controlService(target.value, service.name, action));
  busyUnit.value = "";
}

async function showLogs(service: Service) {
  try {
    const text = await sudo.run(target.value, () => api.serviceLogs(target.value, service.name));
    if (text !== undefined) logs.value = { name: service.name, text };
  } catch (e) {
    toasts.error(e);
  }
}

function editJob(item: CronJob | "new") {
  Object.assign(job, item === "new" ? { schedule: "0 3 * * *", command: "", enabled: true } : item);
  editing.value = item;
}
async function writeJob(line: number | null, value: Omit<CronJob, "line"> | null) {
  const before = schedules.value!.crontab;
  try {
    await api.saveCrontab(target.value, before, editCrontab(before, line, value));
    editing.value = null;
  } catch (e) {
    toasts.error(e);
  }
  await load(true);
}

const statusColor = (s: Service) => (s.active === "active" ? "bg-success" : s.active === "failed" ? "bg-danger" : "bg-muted/50");
</script>

<template>
  <div class="flex h-full flex-col">
    <header class="flex shrink-0 flex-wrap items-center gap-2 border-b border-line p-3">
      <TargetSelect v-if="!multiHost" v-model="target" />
      <div class="flex max-w-full gap-1 overflow-x-auto" role="tablist">
        <button v-for="item in tabs" :key="item.id" class="seg" role="tab" :aria-selected="tab === item.id" @click="tab = item.id"><component :is="item.icon" :size="15" />{{ $t(item.id === "diagnostics" ? "pro.diagnostics" : `ops.${item.id}`) }}</button>
      </div>
      <template v-if="target && !multiHost">
        <button v-if="tab === 'forwards'" class="q-btn ml-auto" @click="forwards?.add()"><Plus :size="15" />{{ $t("forwards.add") }}</button>
        <div v-else-if="tab === 'processes' || tab === 'services'" class="relative ml-auto w-56">
          <Search :size="14" class="pointer-events-none absolute top-3 left-3 text-muted" />
          <input v-model="query" class="q-input pl-9!" :placeholder="$t('ops.filter')" :aria-label="$t('ops.filter')" />
        </div>
        <button v-else-if="tab === 'schedules'" class="q-btn ml-auto" :disabled="!schedules?.editable" @click="editJob('new')"><Plus :size="15" />{{ $t("ops.addJob") }}</button>
        <button v-if="tab !== 'forwards' && tab !== 'metrics' && tab !== 'diagnostics' && tab !== 'history'" class="icon-btn" :title="$t('files.refresh')" :aria-label="$t('files.refresh')" @click="load()"><RotateCw :size="16" :class="{ 'animate-spin': loading }" /></button>
      </template>
    </header>

    <EmptyState v-if="!target && !multiHost" class="flex-1 justify-center" :icon="Gauge" :title="$t('empty.ops.title')" :body="$t('empty.ops.body')" />
    <ForwardsTab v-show="target && tab === 'forwards'" ref="forwards" :target="target" />
    <BatchCommands v-if="tab === 'batch' && ui.view === 'ops' && data.vault?.unlocked" />
    <MonitorBoard v-else-if="tab === 'board' && ui.view === 'ops' && data.vault?.unlocked" @detail="detail" />
    <MetricHistory v-else-if="target && tab === 'history' && ui.view === 'ops' && data.vault?.unlocked" :key="target" :target="target" @live="tab = 'metrics'" />
    <Diagnostics v-else-if="target && tab === 'diagnostics' && ui.view === 'ops' && data.vault?.unlocked" :key="target" :target="target" />
    <div v-else-if="target && tab === 'metrics'" class="mx-auto min-h-0 w-full max-w-xl flex-1 pt-5"><MetricsPanel :follow="ui.view === 'ops' ? target : ''" /></div>
    <div v-else-if="target && tab !== 'forwards' && error" class="grid flex-1 place-content-center justify-items-center gap-4 p-8 text-center">
      <p class="max-w-md leading-relaxed text-muted" data-selectable>{{ error }}</p>
      <button class="q-btn" @click="load()"><RotateCw :size="15" />{{ $t("common.retry") }}</button>
    </div>

    <div v-else-if="target && tab === 'processes'" :ref="processList.setBox" class="min-h-0 flex-1 overflow-auto" @scroll.passive="processList.onScroll">
      <table class="w-full table-fixed text-left tabular-nums">
        <thead class="sticky top-0 z-10 bg-surface text-xs text-muted">
          <tr class="h-9">
            <th class="w-20 pl-4 font-medium"><button :class="{ 'text-accent': sortBy === 'pid' }" @click="sortBy = 'pid'">PID</button></th>
            <th class="w-28 font-medium max-md:hidden">{{ $t("ops.user") }}</th>
            <th class="w-20 font-medium"><button :class="{ 'text-accent': sortBy === 'cpu' }" @click="sortBy = 'cpu'">CPU</button></th>
            <th class="w-24 font-medium"><button :class="{ 'text-accent': sortBy === 'rss' }" @click="sortBy = 'rss'">{{ $t("metrics.memory") }}</button></th>
            <th class="w-32 font-medium max-lg:hidden">{{ $t("ops.elapsed") }}</th>
            <th class="font-medium">{{ $t("ops.command") }}</th>
            <th class="w-12" />
          </tr>
        </thead>
        <tbody>
          <tr v-if="processBefore" aria-hidden="true"><td colspan="7" class="p-0!" :style="{ height: `${processBefore}px` }" /></tr>
          <tr v-for="p in processRows" :key="p.pid" data-row class="group h-9 border-b border-line/50 hover:bg-hover">
            <td class="pl-4 text-muted">{{ p.pid }}</td>
            <td class="truncate max-md:hidden">{{ p.user }}</td>
            <td :class="{ 'text-warning': p.cpu >= 50 }">{{ p.cpu.toFixed(1) }}%</td>
            <td>{{ formatBytes(p.rss) }}</td>
            <td class="text-muted max-lg:hidden">{{ p.elapsed }}</td>
            <td class="truncate font-mono text-[11.5px]" :title="p.command" data-selectable>{{ p.command }}</td>
            <td><button v-if="p.pid > 1" class="icon-btn hover:text-danger! md:opacity-0 md:group-hover:opacity-100 md:focus-visible:opacity-100" :title="$t('ops.end')" :aria-label="$t('ops.end')" @click="doomed = p"><X :size="15" /></button></td>
          </tr>
          <tr v-if="processAfter" aria-hidden="true"><td colspan="7" class="p-0!" :style="{ height: `${processAfter}px` }" /></tr>
        </tbody>
      </table>
    </div>

    <ul v-else-if="target && tab === 'services'" :ref="serviceList.setBox" class="min-h-0 flex-1 overflow-auto" @scroll.passive="serviceList.onScroll">
      <li v-if="serviceBefore" aria-hidden="true" :style="{ height: `${serviceBefore}px` }" />
      <li v-for="s in serviceRows" :key="s.name" data-row class="group flex h-13 items-center gap-3.5 border-b border-line/50 px-4 hover:bg-hover">
        <span class="size-2 shrink-0 rounded-full" :class="statusColor(s)" />
        <div class="min-w-0 flex-1">
          <p class="truncate font-medium">{{ s.name.replace(/\.service$/, "") }}</p>
          <p class="truncate text-xs text-muted">{{ s.description }}</p>
        </div>
        <span class="w-20 text-xs text-muted max-md:hidden">{{ s.sub }}</span>
        <button v-if="s.startup === 'enabled' || s.startup === 'disabled'" class="switch" role="switch" :aria-checked="s.startup === 'enabled'" :aria-label="$t('ops.startup')" :title="$t('ops.startup')" :disabled="!!busyUnit" @click="control(s, s.startup === 'enabled' ? 'disable' : 'enable')" />
        <span v-else class="w-9 truncate text-[11px] text-muted" :title="s.startup">{{ s.startup }}</span>
        <LoaderCircle v-if="busyUnit === s.name" :size="16" class="mx-14 animate-spin text-accent" />
        <div v-else class="flex w-33 justify-end">
          <button class="icon-btn" :title="$t('ops.logs')" :aria-label="$t('ops.logs')" @click="showLogs(s)"><FileText :size="15" /></button>
          <template v-if="s.active === 'active'">
            <button class="icon-btn" :title="$t('ops.restart')" :aria-label="$t('ops.restart')" :disabled="!!busyUnit" @click="control(s, 'restart')"><RotateCw :size="15" /></button>
            <button class="icon-btn hover:text-danger!" :title="$t('ops.stop')" :aria-label="$t('ops.stop')" :disabled="!!busyUnit" @click="control(s, 'stop')"><Square :size="14" /></button>
          </template>
          <button v-else class="icon-btn hover:text-success!" :title="$t('ops.start')" :aria-label="$t('ops.start')" :disabled="!!busyUnit" @click="control(s, 'start')"><Play :size="15" /></button>
        </div>
      </li>
      <li v-if="serviceAfter" aria-hidden="true" :style="{ height: `${serviceAfter}px` }" />
    </ul>

    <div v-else-if="target && tab === 'schedules' && schedules" class="min-h-0 flex-1 space-y-6 overflow-auto p-4 md:p-6">
      <section v-if="schedules.dsm !== null">
        <h2 class="mb-2.5 font-semibold">{{ $t('ops.dsm') }}</h2>
        <pre v-if="schedules.dsm" class="q-card overflow-x-auto p-4 font-mono text-xs leading-relaxed" data-selectable>{{ schedules.dsm }}</pre>
        <p v-else class="q-card p-4 text-muted">{{ $t('ops.noDsm') }}</p>
      </section>
      <section>
        <h2 class="mb-2.5 text-xs font-medium text-muted">{{ $t("ops.userJobs") }}</h2>
        <p v-if="!schedules.editable" class="q-card p-4 text-muted">{{ $t("ops.readOnlySchedule") }}</p>
        <p v-else-if="!jobs.length" class="q-card p-6 text-center text-muted">{{ $t("ops.noJobs") }}</p>
        <ul v-else class="space-y-2">
          <li v-for="item in jobs" :key="item.line" class="q-card flex items-center gap-4 px-4 py-3">
            <button class="switch" role="switch" :aria-checked="item.enabled" :aria-label="$t('ops.jobEnabled')" @click="writeJob(item.line, { ...item, enabled: !item.enabled })" />
            <code class="w-32 shrink-0 font-mono text-xs text-accent">{{ item.schedule }}</code>
            <code class="min-w-0 flex-1 truncate font-mono text-xs" :class="{ 'text-muted': !item.enabled }" :title="item.command" data-selectable>{{ item.command }}</code>
            <button class="icon-btn" :aria-label="$t('common.edit')" @click="editJob(item)"><Pencil :size="14" /></button>
            <button class="icon-btn hover:text-danger!" :aria-label="$t('common.delete')" @click="writeJob(item.line, null)"><Trash2 :size="15" /></button>
          </li>
        </ul>
      </section>
      <section v-if="schedules.timers"><h2 class="mb-2.5 text-xs font-medium text-muted">{{ $t("ops.timers") }}</h2><pre class="q-card overflow-x-auto p-4 font-mono text-[11.5px] leading-relaxed" data-selectable>{{ schedules.timers }}</pre></section>
      <section v-for="[name, body] in schedules.system" :key="name"><h2 class="mb-2.5 font-mono text-xs text-muted">{{ name }}</h2><pre class="q-card overflow-x-auto p-4 font-mono text-[11.5px] leading-relaxed" data-selectable>{{ body }}</pre></section>
    </div>

    <AppDialog :open="!!doomed" width="460px" :title="$t('ops.endTitle', { pid: doomed?.pid })" :description="$t('ops.endBody')" @update:open="doomed = null">
      <p class="font-mono text-xs leading-relaxed break-all text-muted">{{ doomed?.command }}</p>
      <template #footer>
        <button class="q-btn text-danger!" @click="end(true)"><Skull :size="15" />{{ $t("ops.forceEnd") }}</button>
        <button class="q-btn q-btn-primary" @click="end(false)">{{ $t("ops.end") }}</button>
      </template>
    </AppDialog>
    <AppDialog :open="!!logs" width="980px" :title="logs?.name ?? ''" @update:open="logs = null">
      <pre class="h-[62vh] overflow-auto rounded-xl border border-line bg-terminal p-4 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap" data-selectable>{{ logs?.text }}</pre>
    </AppDialog>
    <AppDialog :open="!!editing" width="500px" :title="$t(editing === 'new' ? 'ops.addJob' : 'ops.editJob')" @update:open="editing = null">
      <form id="job-form" class="space-y-4" @submit.prevent="writeJob(editing === 'new' ? null : editing!.line, { ...job })">
        <Field :label="$t('ops.schedule')" :hint="$t('ops.scheduleHint')"><input v-model.trim="job.schedule" class="q-input font-mono" required spellcheck="false" /></Field>
        <Field :label="$t('ops.command')"><input v-model.trim="job.command" class="q-input font-mono" required spellcheck="false" /></Field>
      </form>
      <template #footer>
        <button class="q-btn" @click="editing = null">{{ $t("common.cancel") }}</button>
        <button class="q-btn q-btn-primary" type="submit" form="job-form">{{ $t("common.save") }}</button>
      </template>
    </AppDialog>
  </div>
</template>
