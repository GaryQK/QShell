<script setup lang="ts">
import { dateFormat } from "@/lib/dates";
import {
  Activity, ArchiveRestore, Bell, BellOff, Copy, Settings2, RefreshCw, Plus, Box, Boxes, Download, FileText, HardDrive, Layers, Network, Pause, Play, RotateCw, Search, Square, SquareTerminal, Trash2, Workflow,
} from "@lucide/vue";
import { computed, defineAsyncComponent, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import DockerOutput from "./DockerOutput.vue";
import ContainerMetrics from "./ContainerMetrics.vue";
import { complete, sample, type History } from "@/lib/containerStats";
import { useDataStore } from "@/stores/data";
import ContainerBackups from "./ContainerBackups.vue";
import { condition, healthChanges, problem, type Condition } from "@/lib/containerHealth";
import ContainerConfigDialog from "./ContainerConfigDialog.vue";
import ContainerDialog from "./ContainerDialog.vue";
import ComposeProjects from "./ComposeProjects.vue";
import BatchImages from "./BatchImages.vue";
import StoragePreview from "./StoragePreview.vue";
import ImageUpdateDialog from "./ImageUpdateDialog.vue";
import { pullImage } from "@/lib/imageUpdates";
import ComposeDialog from "./ComposeDialog.vue";
import EmptyState from "@/components/EmptyState.vue";
import TargetSelect from "@/components/TargetSelect.vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, savedTarget, type ComposeDocument } from "@/lib/api";
import { composeProjects, containerName, portList, type ComposeAction, type Container, type Image, type Net, type Project, type Stats, type Volume } from "@/lib/docker";
import { formatBytes } from "@/lib/format";
import { useSessionStore } from "@/stores/sessions";
import { useSudoStore } from "@/stores/sudo";
import { errorText, useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

type Tab = "containers" | "compose" | "images" | "volumes" | "networks";
const FileEditor = defineAsyncComponent(() => import("@/features/files/FileEditor.vue"));
const { t } = useI18n();
const ui = useUiStore();
const sudo = useSudoStore();
const toasts = useToastStore();
const sessions = useSessionStore();
const tabs = [
  { id: "containers", icon: Box }, { id: "compose", icon: Workflow }, { id: "images", icon: Layers },
  { id: "volumes", icon: HardDrive }, { id: "networks", icon: Network },
] as const;

const target = ref("");
const tab = ref<Tab>("containers");
const query = ref("");
const loading = ref(false);
const error = ref("");
const containers = ref<Container[]>([]);
const images = ref<Image[]>([]);
const volumes = ref<Volume[]>([]);
const networks = ref<Net[]>([]);
const data = useDataStore();
const stats = ref<Record<string, History>>({});
const selected = ref("");
const monitored = computed(() => containers.value.find(c => c.Id === selected.value && c.State === "running"));
const busy = ref<string[]>([]);
const removing = ref<{ title: string; path: string; key: string } | null>(null);
const output = ref<{ title: string; text?: string; container?: string; candidates?: Container[] } | null>(null);
const configuring = ref<Container>();
const checking = ref<Container>();
const report = ref<"images" | "storage" | "backups">();
const issuesOnly = ref(false), muted = ref(false), stale = ref(false);
const issues = computed(() => containers.value.filter(c => problem(condition(c))).length);
const healthy = computed(() => containers.value.filter(c => condition(c) === "healthy").length);
const unverified = computed(() => containers.value.filter(c => condition(c) === "unverified").length);
let baseline:Map<string,Condition> | undefined;
let sampleRequest = 0, sampling = false;
function acceptContainers(rows:Container[]) {
  const { states, raised, recovered } = healthChanges(rows, baseline);
  baseline = states;
  containers.value = rows;
  if (checking.value && !rows.some(c => c.Id === checking.value?.Id)) checking.value = undefined;
  const active = new Set(rows.filter(c => c.State === "running").map(c => c.Id));
  for (const id of Object.keys(stats.value)) if (!active.has(id)) delete stats.value[id];
  if (!active.has(selected.value)) selected.value = "";
  stale.value = false;
  if (!muted.value) {
    if (raised) toasts.error(t("pro.healthRaised", {count:raised}));
    if (recovered) toasts.success(t("pro.healthRecovered", {count:recovered}));
  }
}
const launch = ref<{source?:Container}>();
const deployment = ref<{project?:Project;action?:ComposeAction}>();
const endpoint = computed(() => data.hosts.find(h => h.id === target.value));
const route = computed(() => endpoint.value && JSON.stringify(savedTarget(endpoint.value)));
const enabled = computed(() => ui.view === "docker" && !!data.vault?.unlocked);
const hostTitle = computed(() => {
  const h = endpoint.value;
  return h?.address ? `${h.name} · ${h.username}@${h.address}:${h.port}` : picker.value?.nameOf(target.value) || target.value;
});
function closeOutput() { output.value = null; }
watch([target, enabled, route], () => {
  closeOutput();
  sampleRequest++;
  sampling = false;
  baseline = undefined;
  issuesOnly.value = muted.value = stale.value = false;
  configuring.value = undefined;
  report.value = undefined;
  checking.value = undefined;
  if (deployment.value?.project) deployment.value = undefined;
}, { flush: "sync" });
const pulling = ref(false);
const imageName = ref("");
const editing = ref<{ file: { name: string; path: string }; document: ComposeDocument } | null>(null);
const editorUsed = ref(false);
watch(editing, (file) => { if (file) editorUsed.value = true; }, { flush: "sync" });

const hit = (text: string) => text.toLowerCase().includes(query.value.toLowerCase().trim());
const projects = computed(() => composeProjects(containers.value));
const shown = computed(() => ({
  containers: containers.value.filter((c) => (!issuesOnly.value || problem(condition(c))) && hit(`${containerName(c)} ${c.Image}`)),
  images: images.value.filter((i) => hit((i.RepoTags ?? []).join(" ") || i.Id)),
  volumes: volumes.value.filter((v) => hit(v.Name)),
  networks: networks.value.filter((n) => hit(n.Name)),
}));

let request = 0;
async function load() {
  const host = target.value;
  if (!host || !enabled.value) return;
  const get = <T,>(path: string) => api.docker<T>(host, "GET", path);
  const current = ++request;
  loading.value = true;
  try {
    const all = await sudo.run(host, async () => current !== request ? undefined :
      Promise.all([
        get<Container[]>("/containers/json?all=1"), get<Image[]>("/images/json?digests=1"),
        get<{ Volumes: Volume[] | null }>("/volumes"), get<Net[]>("/networks"),
      ]),
    );
    if (current !== request) return;
    if (!all) {
      resetStats();
      error.value = t("errors.needs_sudo");
      return;
    }
    acceptContainers(all[0]);
    images.value = all[1].sort((a, b) => b.Created - a.Created);
    volumes.value = all[2].Volumes ?? [];
    networks.value = all[3];
    error.value = "";
    void loadStats();
    return true;
  } catch (e) {
    if (current === request) {
      resetStats();
      error.value = errorText(e);
    }
  } finally {
    if (current === request) loading.value = false;
  }
}

let measuring = false;
let generation = 0;
function resetStats() {
  generation++;
  measuring = false;
  selected.value = "";
  stats.value = {};
}
function visible() {
  return ui.view === "docker" && tab.value === "containers" && data.vault?.unlocked && !ui.hidden && !document.hidden;
}
const readAt = new Map<string, number>();
async function loadStats() {
  if (measuring || !visible() || !target.value || error.value) return;
  measuring = true;
  const token = generation;
  const host = target.value;
  const queue = containers.value.filter(c => c.State === "running").map(c => c.Id);
  const worker = async () => {
    for (let id = queue.shift(); id && token === generation && visible(); id = queue.shift()) {
      const previous = stats.value[id];
      try {
        // The first reading takes the engine a second or two. Later ones only
        // need the current counters, as long as the previous ones are recent.
        const recent = previous && Date.now() - (readAt.get(id) ?? 0) < 30_000;
        const value = await api.docker<Stats>(host, "GET", `/containers/${id}/stats?stream=false${recent ? "&one-shot=true" : ""}`);
        readAt.set(id, Date.now());
        if (token !== generation || !visible() || !containers.value.some(c => c.Id === id && c.State === "running")) continue;
        if (stats.value[id] === previous) stats.value[id] = sample(recent ? complete(value, previous) : value, previous);
      } catch {
        if (token === generation) delete stats.value[id];
      }
    }
  };
  try { await Promise.all(Array.from({ length: 4 }, worker)); }
  finally { if (token === generation) measuring = false; }
}
const timer = setInterval(loadStats, 5000);

// Event streams can disconnect or omit health events on older engines. Sample
// just the summary every 30s, never retry sudo or overlap a full inventory load.
async function pollHealth() {
  if (sampling || !enabled.value || !target.value || document.hidden || loading.value || error.value || !baseline) return;
  const inventory = request, token = ++sampleRequest;
  const valid = () => inventory === request && token === sampleRequest && enabled.value && !document.hidden;
  sampling = true;
  try {
    const rows = await api.docker<Container[]>(target.value,"GET","/containers/json?all=1");
    if (valid()) acceptContainers(rows);
  } catch { if (valid()) stale.value = true; }
  finally { if (token === sampleRequest) sampling = false; }
}
const healthTimer = setInterval(pollHealth,30000);
document.addEventListener("visibilitychange",pollHealth);

// Reload when something changes on the server, including changes made elsewhere.
let disposed = false;
let events = "";
let pending: ReturnType<typeof setTimeout> | undefined;
function follow() {
  if (disposed) return;
  if (events) void api.stopMonitor(events);
  events = crypto.randomUUID();
  const id = events;
  const filters = encodeURIComponent('{"type":["container","image","volume","network"],"event":["create","start","die","destroy","health_status","health_status: healthy","health_status: unhealthy","health_status: starting","restart","oom","pause","unpause","rename","pull","tag","untag","delete","connect","disconnect"]}');
  api
    .dockerStream(id, target.value, "GET", `/events?filters=${filters}`, false, () => {
      if (id !== events) return;
      clearTimeout(pending);
      pending = setTimeout(load, 400);
    })
    .catch(() => {});
}
watch([target, route], async ([host, snapshot]) => {
  request++;
  clearTimeout(pending);
  launch.value=deployment.value=undefined;
  removing.value=editing.value=null;
  if (events) void api.stopMonitor(events);
  events="";
  containers.value = [];
  images.value = [];
  volumes.value = [];
  networks.value = [];
  resetStats();
  error.value = "";
  if (await load() && enabled.value && host === target.value && snapshot === route.value) follow();
});
watch(enabled, async active => {
  if (!active) {
    request++;
    loading.value = false;
    resetStats();
    if (events) void api.stopMonitor(events);
    events="";
    clearTimeout(pending);
  } else if (target.value) {
    if (await load() && enabled.value) follow();
  }
});
watch(tab, () => {
  resetStats();
  query.value = "";
  void loadStats();
});
onBeforeUnmount(() => {
  disposed = true;
  request++;
  resetStats();
  clearInterval(timer);
  clearInterval(healthTimer);
  document.removeEventListener("visibilitychange",pollHealth);
  clearTimeout(pending);
  if (events) void api.stopMonitor(events);
  events = "";
  closeOutput();
});

async function act(key: string, action: () => Promise<unknown>) {
  const host = target.value, snapshot = route.value;
  busy.value.push(key);
  try {
    await sudo.run(host, async () => {
      if (enabled.value && host === target.value && snapshot === route.value) return action();
    });
  } catch (e) {
    toasts.error(e);
  }
  busy.value = busy.value.filter((k) => k !== key);
  await load();
}
const control = (c: Container, verb: string) => act(c.Id, () => {
  delete stats.value[c.Id];
  return api.docker(target.value, "POST", `/containers/${c.Id}/${verb}`);
});

async function confirmRemove() {
  const item = removing.value!;
  removing.value = null;
  await act(item.key, () => api.docker(target.value, "DELETE", item.path));
}

function openLogCenter(project?: Project) {
  output.value = {
    title: t("pro.logCenter") + " · " + (project?.name ?? hostTitle.value),
    candidates: project?.containers ?? containers.value,
  };
}
function showLogs(c: Container) {
  output.value = { title: containerName(c), container: c.Id };
}

async function pull() {
  let name = imageName.value.trim();
  if (!name) return;
  if (!name.includes("@") && !/:[^/]+$/.test(name)) name += ":latest";
  pulling.value = true;
  const host = target.value;
  ui.jobs++;
  try {
    await pullImage(host, name, line => { if (host === target.value) progress.value = line; });
    if (host !== target.value) return;
    toasts.success(t("docker.pulled", { name }));
    imageName.value = "";
  } catch (e) {
    toasts.error(e);
  } finally {
    ui.jobs--;
    pulling.value = false;
    progress.value = "";
    if (host === target.value) await load();
  }
}
const progress = ref("");

function editFile(project: Project, path: string) {
  const { name, directory, files } = project;
  editing.value = { file: { name: path.split("/").pop()!, path }, document: { name, directory, files: [...files], path } };
}

const picker = ref<InstanceType<typeof TargetSelect>>();
function openShell(c: Container) {
  sessions.open(target.value, `${containerName(c)} @ ${picker.value?.nameOf(target.value)}`, { container: c.Id });
  ui.view = "terminal";
}

const date = dateFormat({ dateStyle: "medium" });
const stateColor: Record<string, string> = { running: "bg-success", paused: "bg-warning", restarting: "bg-warning animate-pulse", dead: "bg-danger" };
const builtinNetworks = ["bridge", "host", "none"];
</script>

<template>
  <div class="flex h-full flex-col">
    <header class="flex shrink-0 flex-wrap items-center gap-2 border-b border-line p-3">
      <TargetSelect ref="picker" v-model="target" />
      <div class="flex max-w-full gap-1 overflow-x-auto" role="tablist">
        <button v-for="item in tabs" :key="item.id" class="seg" role="tab" :aria-selected="tab === item.id" @click="tab = item.id"><component :is="item.icon" :size="15" />{{ $t(`docker.${item.id}`) }}</button>
      </div>
      <template v-if="target">
        <button v-if="tab==='containers' && !error" class="q-btn" @click="launch={}"><Plus :size="15" />{{ $t('pro.newContainer') }}</button>
        <button v-if="tab==='containers' && !error" class="q-btn" :disabled="!containers.length || loading" @click="openLogCenter()"><FileText :size="15" />{{ $t('pro.logCenter') }}</button>
        <button v-if="tab==='containers' && !error" class="q-btn" :disabled="loading" @click="report='backups'"><ArchiveRestore :size="15" />{{ $t('pro.backups') }}</button>
        <button v-if="tab==='compose' && !error" class="q-btn" @click="deployment={}"><Plus :size="15" />{{ $t('pro.newProject') }}</button>
        <button v-if="!error && (tab === 'containers' || tab === 'images')" class="q-btn" :disabled="!containers.length || loading" @click="report = 'images'"><RefreshCw :size="15" />{{ $t('pro.batchImages') }}</button>
        <button v-if="!error" class="q-btn" @click="report = 'storage'"><HardDrive :size="15" />{{ $t('pro.storagePreview') }}</button>
        <div class="relative ml-auto w-48">
          <Search :size="14" class="pointer-events-none absolute top-3 left-3 text-muted" />
          <input v-model="query" class="q-input pl-9!" :placeholder="$t('ops.filter')" :aria-label="$t('ops.filter')" />
        </div>
        <button class="icon-btn" :title="$t('files.refresh')" :aria-label="$t('files.refresh')" @click="load"><RotateCw :size="16" :class="{ 'animate-spin': loading }" /></button>
      </template>
    </header>

    <EmptyState v-if="!target" class="flex-1 justify-center" :icon="Boxes" :title="$t('empty.docker.title')" :body="$t('empty.docker.body')" />
    <div v-else-if="error" class="grid flex-1 place-content-center justify-items-center gap-4 p-8 text-center">
      <p class="max-w-md leading-relaxed text-muted" data-selectable>{{ error }}</p>
      <button class="q-btn" @click="load"><RotateCw :size="15" />{{ $t("common.retry") }}</button>
    </div>

    <div v-else class="min-h-0 flex-1 overflow-auto p-4 md:p-5">
      <div v-if="tab === 'containers' && containers.length" class="mb-3 flex flex-wrap items-center gap-3 rounded-xl border border-line bg-surface px-4 py-2 text-xs">
        <strong class="inline-flex items-center gap-2"><Activity :size="16" />{{ $t('pro.healthOverview') }}</strong>
        <span class="text-success">{{ $t('pro.health_healthy') }} · {{ healthy }}</span>
        <span class="text-muted">{{ $t('pro.health_unverified') }} · {{ unverified }}</span>
        <button class="seg" :aria-pressed="issuesOnly" :class="{'bg-danger/10 text-danger!':issues || issuesOnly}" @click="issuesOnly = !issuesOnly">{{ $t('pro.healthIssues') }} · {{ issues }}</button>
        <span v-if="stale" role="status" class="text-warning">{{ $t('pro.healthStale') }}</span>
        <button class="ml-auto inline-flex items-center gap-2 text-muted hover:text-text" :aria-pressed="muted" @click="muted=!muted"><component :is="muted ? BellOff : Bell" :size="15" />{{ $t(muted?'pro.healthMuted':'pro.healthNotices') }}</button>
      </div>
      <p v-if="tab === 'containers' && issuesOnly && !shown.containers.length" class="p-4 text-center text-muted">{{ $t('pro.healthEmpty') }}</p>
      <div v-if="tab === 'containers'" class="grid gap-3 xl:grid-cols-2">
        <article v-for="c in shown.containers" :key="c.Id" class="q-card flex items-center gap-4 p-4" :class="problem(condition(c)) ? 'border-danger/45!' : { 'opacity-65': c.State !== 'running' && c.State !== 'paused' }">
          <span class="size-2.5 shrink-0 rounded-full" :class="problem(condition(c)) ? 'bg-danger' : stateColor[c.State] ?? 'bg-muted/50'" :title="c.State" />
          <div class="min-w-0 flex-1">
            <p class="truncate font-semibold">{{ containerName(c) }}</p>
            <p class="mt-0.5 truncate font-mono text-[11.5px] text-muted">{{ c.Image }}</p>
            <p class="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted tabular-nums">
              <span v-if="condition(c) !== 'inactive'" class="rounded-md px-2 py-0.5" :class="problem(condition(c)) ? 'bg-danger/10 text-danger' : condition(c)==='healthy' ? 'bg-success/10 text-success' : 'bg-hover text-muted'">{{ $t('pro.health_'+condition(c)) }}</span>
              <span>{{ c.Status }}</span>
              <button v-if="c.State === 'running'" class="inline-flex items-center gap-2 rounded-md bg-accent/10 px-2 py-1 text-accent hover:bg-accent/20" :title="$t('pro.containerTrends')" :aria-label="$t('pro.containerTrends')+' · '+containerName(c)" @click="selected=c.Id">
                <Activity :size="14" />
                <span v-if="stats[c.Id]?.current.cpu != null">CPU {{ stats[c.Id]!.current.cpu!.toFixed(1) }}%</span>
                <span v-else>{{ $t('pro.containerTrends') }}</span>
                <span v-if="stats[c.Id]?.current.memory != null" class="text-accent-alt">{{ formatBytes(stats[c.Id]!.current.memory!) }}</span>
              </button>
              <span v-for="port in portList(c)" :key="port" class="rounded-md bg-hover px-1.5 py-0.5 font-mono text-[10.5px]">{{ port }}</span>
            </p>
          </div>
          <div class="grid shrink-0 grid-cols-3" :class="{ 'pointer-events-none animate-pulse opacity-50': busy.includes(c.Id) }">
            <button class="icon-btn" :title="$t('pro.configEdit')" :aria-label="$t('pro.configEdit')" @click="configuring=c"><Settings2 :size="15" /></button>
            <button class="icon-btn" :title="$t('pro.cloneContainer')" @click="launch={source:c}"><Copy :size="15" /></button>
            <button class="icon-btn" :title="$t('pro.checkImage')" :aria-label="$t('pro.checkImage')" @click="checking=c"><RefreshCw :size="15" /></button>
            <button class="icon-btn" :title="$t('ops.logs')" :aria-label="$t('ops.logs')" @click="showLogs(c)"><FileText :size="15" /></button>
            <template v-if="c.State === 'running'">
              <button class="icon-btn" :title="$t('docker.shell')" :aria-label="$t('docker.shell')" @click="openShell(c)"><SquareTerminal :size="16" /></button>
              <button class="icon-btn" :title="$t('ops.restart')" :aria-label="$t('ops.restart')" @click="control(c, 'restart')"><RotateCw :size="15" /></button>
              <button class="icon-btn" :title="$t('docker.pause')" :aria-label="$t('docker.pause')" @click="control(c, 'pause')"><Pause :size="15" /></button>
              <button class="icon-btn" :title="$t('ops.stop')" :aria-label="$t('ops.stop')" @click="control(c, 'stop')"><Square :size="14" /></button>
            </template>
            <button v-else class="icon-btn hover:text-success!" :title="$t('ops.start')" :aria-label="$t('ops.start')" @click="control(c, c.State === 'paused' ? 'unpause' : 'start')"><Play :size="15" /></button>
            <button class="icon-btn hover:text-danger!" :title="$t('common.delete')" :aria-label="$t('common.delete')" @click="removing = { title: containerName(c), path: `/containers/${c.Id}?force=1`, key: c.Id }"><Trash2 :size="15" /></button>
          </div>
        </article>
      </div>

      <ComposeProjects v-else-if="tab === 'compose'" :projects="projects" :query="query" @edit="editFile" @logs="showLogs" @project-logs="openLogCenter"
        @check="checking=$event" @action="(project, action) => deployment = {project, action}" />

      <template v-else>
        <form v-if="tab === 'images'" class="mb-4 flex flex-wrap items-center gap-2.5" @submit.prevent="pull">
          <input v-model="imageName" class="q-input max-w-sm font-mono" placeholder="nginx:alpine" :aria-label="$t('docker.imageName')" :disabled="pulling" autocapitalize="off" spellcheck="false" />
          <button class="q-btn q-btn-primary" :disabled="pulling || !imageName.trim()"><Download :size="15" :class="{ 'animate-bounce': pulling }" />{{ $t("docker.pull") }}</button>
          <span class="min-w-0 flex-1 truncate font-mono text-xs text-muted">{{ progress }}</span>
        </form>
        <ul class="q-card divide-y divide-line overflow-hidden">
          <template v-if="tab === 'images'">
            <li v-for="i in shown.images" :key="i.Id" class="flex items-center gap-4 px-4 py-3">
              <Layers :size="17" class="shrink-0 text-accent" />
              <div class="min-w-0 flex-1"><p class="truncate font-medium">{{ i.RepoTags?.join(", ") || $t("docker.untagged") }}</p><p class="font-mono text-[11.5px] text-muted">{{ i.Id.slice(7, 19) }}</p></div>
              <span class="text-xs text-muted max-md:hidden">{{ date.format(i.Created * 1000) }}</span><span class="w-20 text-right text-muted tabular-nums">{{ formatBytes(i.Size) }}</span>
              <button class="icon-btn hover:text-danger!" :aria-label="$t('common.delete')" @click="removing = { title: i.RepoTags?.[0] ?? i.Id.slice(7, 19), path: `/images/${encodeURIComponent(i.RepoTags?.[0] ?? i.Id)}`, key: i.Id }"><Trash2 :size="15" /></button>
            </li>
          </template>
          <template v-else-if="tab === 'volumes'">
            <li v-for="v in shown.volumes" :key="v.Name" class="flex items-center gap-4 px-4 py-3">
              <HardDrive :size="17" class="shrink-0 text-accent" />
              <div class="min-w-0 flex-1"><p class="truncate font-medium">{{ v.Name }}</p><p class="truncate font-mono text-[11.5px] text-muted" data-selectable>{{ v.Mountpoint }}</p></div>
              <span class="text-xs text-muted">{{ v.Driver }}</span>
              <button class="icon-btn hover:text-danger!" :aria-label="$t('common.delete')" @click="removing = { title: v.Name, path: `/volumes/${encodeURIComponent(v.Name)}`, key: v.Name }"><Trash2 :size="15" /></button>
            </li>
          </template>
          <template v-else>
            <li v-for="n in shown.networks" :key="n.Id" class="flex items-center gap-4 px-4 py-3">
              <Network :size="17" class="shrink-0 text-accent" />
              <div class="min-w-0 flex-1"><p class="truncate font-medium">{{ n.Name }}</p><p class="font-mono text-[11.5px] text-muted">{{ n.IPAM?.Config?.map((c) => c.Subnet).join(", ") }}</p></div>
              <span class="text-xs text-muted">{{ n.Driver }}</span>
              <button class="icon-btn hover:text-danger!" :class="{ invisible: builtinNetworks.includes(n.Name) }" :aria-label="$t('common.delete')" @click="removing = { title: n.Name, path: `/networks/${n.Id}`, key: n.Id }"><Trash2 :size="15" /></button>
            </li>
          </template>
        </ul>
      </template>
    </div>

    <ContainerBackups v-if="report === 'backups'" :target="target" :host="hostTitle" :containers="containers" @close="report=undefined" @refresh="load" />
    <BatchImages v-if="report === 'images'" :target="target" :host="hostTitle" :containers="containers" :images="images" @close="report=undefined" />
    <StoragePreview v-if="report === 'storage'" :target="target" :host="hostTitle" @close="report=undefined" />
    <ImageUpdateDialog v-if="checking" :target="target" :host="hostTitle" :source="checking" :images="images" @close="checking=undefined" @refresh="load" />
    <ContainerConfigDialog v-if="configuring" :target="target" :host="hostTitle" :source="configuring" @close="configuring=undefined" @refresh="load" />
    <ContainerDialog v-if="launch" :target="target" :source="launch.source" @close="launch=undefined" @refresh="load" />
    <ContainerMetrics v-if="monitored" :title="containerName(monitored)+' · '+$t('pro.containerTrends')" :history="stats[monitored.Id]" @close="selected=''" />
    <ComposeDialog v-if="deployment" :target="target" :project="deployment.project" :action="deployment.action" :host="hostTitle" :existing="projects.map(p=>p.name)" @result="output=$event" @close="deployment=undefined" @refresh="load" />
    <AppDialog :open="!!removing" width="420px" :title="$t('host.deleteTitle', { name: removing?.title })" :description="$t('docker.deleteBody')" @update:open="removing = null">
      <template #footer>
        <button class="q-btn" @click="removing = null">{{ $t("common.cancel") }}</button>
        <button class="q-btn border-transparent! bg-danger! text-white!" @click="confirmRemove">{{ $t("common.delete") }}</button>
      </template>
    </AppDialog>
    <DockerOutput v-if="output && data.vault?.unlocked && ui.view === 'docker'" :key="output.container ?? output.title" v-bind="output" :host="target" @close="closeOutput" />
    <FileEditor v-if="editorUsed" :target="target" :file="editing?.file ?? null" :compose="editing?.document" :host="picker?.nameOf(target) ?? target" @close="editing = null" />
  </div>
</template>
