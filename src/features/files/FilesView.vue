<script setup lang="ts">
import { dateFormat } from "@/lib/dates";
import {
  Columns2, GripVertical, Link2, Star, ClipboardPaste, FolderTree, House, X, ArrowUp, Download, Eye, EyeOff, File, FileCode, FilePlus, FileUp, Folder, FolderOpen, FolderPlus, FolderSymlink, FolderUp,
  LoaderCircle, Pencil, RotateCw, ShieldEllipsis, SquareTerminal, Trash2, Upload,
} from "@lucide/vue";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as pick } from "@tauri-apps/plugin-dialog";
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useDataStore } from "@/stores/data";
import PopupMenu from "@/components/ui/PopupMenu.vue";
import { mapped } from "@/lib/directories";
import { shellQuote } from "@/lib/format";
import { useI18n } from "vue-i18n";
import EmptyState from "@/components/EmptyState.vue";
import TargetSelect from "@/components/TargetSelect.vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { api, toAppError, type FileEntry } from "@/lib/api";
import { formatBytes, formatMode, parentPath } from "@/lib/format";
import { useRowWindow } from "@/lib/useRowWindow";
import { useSessionStore, type Session } from "@/stores/sessions";
import { useSettingsStore } from "@/stores/settings";
import { errorText, useToastStore } from "@/stores/toasts";
import { useTransferStore } from "@/stores/transfers";
import { useUiStore } from "@/stores/ui";
import PendingDownloads from "./PendingDownloads.vue";
import LocalPane from "./LocalPane.vue";
import TransferSettings from "./TransferSettings.vue";
import TransferPanel from "./TransferPanel.vue";

const FileEditor = defineAsyncComponent(() => import("./FileEditor.vue"));
const props = defineProps<{ session?: Session }>();
defineEmits<{ close: [] }>();
const filter = ref("");
const treeOpen = ref(window.innerWidth >= 1440);
const failure = ref("");
const sshOnly = ref(false);
const offerSsh = ref(false);
const ui = useUiStore();
const sessions = useSessionStore();
const transfers = useTransferStore();
const toasts = useToastStore();

const target = ref(props.session?.target ?? "");
const path = ref("");
const typedPath = ref("");
// Entries are replaced as a whole, never edited, so they need no deep proxies.
const entries = shallowRef<FileEntry[]>([]);
const selected = ref<string[]>([]);
const loading = ref(false);
const settings = useSettingsStore();
const showHidden = computed({ get: () => settings.values.showHidden, set: (on) => (settings.values.showHidden = on) });
const dropping = ref(false);
const editing = ref<FileEntry | null>(null);
const editorUsed = ref(false);
watch(editing, (file) => { if (file) editorUsed.value = true; }, { flush: "sync" });
const deleting = ref<FileEntry[]>([]);
const naming = ref<{ kind: "newFolder" | "newFile" | "rename"; entry?: FileEntry } | null>(null);
const newName = ref("");
const modeOf = ref<FileEntry | null>(null);
const mode = ref(0);

const picker = ref<InstanceType<typeof TargetSelect>>();
const visible = computed(() => {
  const text = filter.value.trim().toLowerCase();
  return entries.value.filter((e) => (showHidden.value || !e.name.startsWith(".")) && e.name.toLowerCase().includes(text));
});
const { setBox, rows, before, after, onScroll, toTop } = useRowWindow(() => visible.value, 40);
watch(path, toTop, { flush: "post" });
const tree = computed(() => {
  const parts = path.value.split("/").filter(Boolean);
  const parents = ["/", ...parts].map((name, depth) => ({
    name, depth, path: "/" + parts.slice(0, depth).join("/"),
  }));
  return [...parents, ...visible.value.filter(e => e.isDir && !e.unreadable).map(e => ({
    name: e.name, path: e.path, depth: parents.length,
  }))];
});
const { t } = useI18n();
const data = useDataStore();
const dual = ref(false);
const highlight = ref(false);
const local = ref<InstanceType<typeof LocalPane>>();
watch([target, sshOnly, failure, () => data.vault?.unlocked, () => ui.view], () => {
  dual.value = highlight.value = false;
});
const menu = ref<{x: number; y: number; entry: FileEntry}>();
const clip = ref<{ action: "copy" | "move"; paths: string[] }>();
const task = ref<{ action: "copy" | "move" | "pack" | "extract"; paths: string[]; dir: string; target: string }>();
const working = ref(false);
const places = ref(false);
const links = ref(false);
const mapping = ref({ shell: "/", files: "/", follow: false });
const bookmarks = ref<string[]>([]);
const recent = ref<string[]>([]);
watch(() => [ui.view, data.vault?.unlocked],()=> {menu.value=undefined;});
const bookmarkKey = () => "qshell.places." + target.value;
function star() {
  bookmarks.value = bookmarks.value.includes(path.value) ? bookmarks.value.filter(p => p !== path.value) : [path.value,...bookmarks.value].slice(0,50);
  if (!target.value.startsWith("quick:")) localStorage.setItem(bookmarkKey(),JSON.stringify(bookmarks.value));
}
function stage() {
  const session = props.session;
  if (!session || sshOnly.value) return;
  const dir = mapped(path.value, mapping.value.files, mapping.value.shell);
  if (!dir) return toasts.error(t("pro.noMap"));
  session.mapping = { ...mapping.value };
  session.directoryCommand = "cd " + shellQuote(dir);
  links.value = false;
}
function follow() {
  const session = props.session;
  if (!session || sshOnly.value) return;
  session.mapping = { ...mapping.value };
  links.value = false;
  if (session.cwd && mapping.value.follow) followDir(session.cwd);
}
function followDir(cwd: string) {
  if (sshOnly.value || !props.session?.mapping?.follow || failure.value) return;
  const {shell,files} = props.session.mapping;
  const dir = mapped(cwd,shell,files);
  if (dir && dir !== path.value) void go(dir);
}
watch(() => props.session?.cwd, cwd => { if (cwd) followDir(cwd); });
function options(event:MouseEvent,entry:FileEntry) {
  if (sshOnly.value || entry.unreadable || working.value) return;
  if (!selected.value.includes(entry.path)) selected.value = [entry.path];
  menu.value = {x:event.clientX,y:event.clientY,entry};
}
function capture(action:"copy"|"move") { clip.value = { action, paths: chosen.value.map(e=>e.path) }; }
function queue(action:"pack"|"extract"|"paste") {
  const data = action === "paste" ? clip.value : {action, paths:chosen.value.map(e=>e.path)};
  if (data && !sshOnly.value && !working.value) task.value = {...data,dir:path.value,target:target.value};
}
async function apply() {
  const job = task.value;
  if (!job || sshOnly.value || job.target !== target.value || working.value) return;
  task.value = undefined;
  working.value = true;
  ui.jobs++;
  try {
    await api.filesAction(job.target,job.dir,job.paths,job.action);
    if (job.target === target.value) {
      if (job.action === "move") clip.value = undefined;
      selected.value = [];
    }
  } catch(e) { toasts.error(e); }
  finally { ui.jobs--; working.value = false; if (job.target === target.value && !sshOnly.value) await refresh(); }
}
let anchor = "";
function selectRange(entry: FileEntry, event: MouseEvent) {
  if (sshOnly.value) return activate(entry);
  const list = visible.value;
  const from = list.findIndex((f) => f.path === anchor);
  const to = list.indexOf(entry);
  if (event.shiftKey && from >= 0) {
    event.preventDefault();
    selected.value = list.slice(Math.min(from, to), Math.max(from, to) + 1).filter((f) => !f.unreadable).map((f) => f.path);
    return;
  }
  anchor = entry.path;
  if (event.currentTarget instanceof HTMLButtonElement) activate(entry);
}
const selectedSet = computed(() => new Set(selected.value));
const chosen = computed(() => visible.value.filter((e) => selectedSet.value.has(e.path)));
const allSelected = computed({
  get: () => visible.value.length > 0 && chosen.value.length === visible.value.length,
  set: (on) => (selected.value = on ? visible.value.filter((e) => !e.unreadable).map((e) => e.path) : []),
});

// Navigation can overlap, including while switching protocols. Only the latest
// request may replace the listing, display an error or clear the loading state.
let request = 0;
// If a remembered SFTP directory is unavailable after reconnecting, retry
// that exact path or explicitly choose home. Never use the SSH working dir.
const failedPath = ref("");
async function go(to: string) {
  const current = ++request;
  if (!target.value) return;
  loading.value = true;
  try {
    const listing = await api.listFiles(target.value, to, sshOnly.value);
    if (current !== request) return;
    failure.value = failedPath.value = "";
    offerSsh.value = false;
    if (listing.path !== path.value) {
      selected.value = [];
      filter.value = anchor = "";
    }
    if (props.session && !sshOnly.value) props.session.filePath = listing.path;
    if (!sshOnly.value) recent.value = [listing.path,...recent.value.filter(d=>d!==listing.path)].slice(0,20);
    menu.value = undefined;
    path.value = listing.path;
    entries.value = listing.entries;
  } catch (error) {
    if (current !== request) return;
    const { code } = toAppError(error);
    offerSsh.value = !sshOnly.value && code.startsWith("sftp_");
    if (failure.value || !path.value || offerSsh.value) {
      failedPath.value = to;
      failure.value = errorText(error);
    } else toasts.error(error);
  } finally {
    if (current === request) {
      loading.value = false;
      typedPath.value = failure.value ? failedPath.value : path.value;
    }
  }
}
const refresh = () => go(failure.value ? failedPath.value : path.value);

// Shell and SFTP roots may be entirely different on a NAS. Never reuse a
// path, selection or action across protocols.
function switchBrowser(readOnly: boolean, initial = "") {
  clip.value = menu.value = task.value = undefined;
  links.value = places.value = false;
  sshOnly.value = readOnly;
  offerSsh.value = dropping.value = false;
  loading.value = false;
  failedPath.value = failure.value = typedPath.value = filter.value = anchor = "";
  path.value = "";
  entries.value = [];
  selected.value = [];
  void go(readOnly ? "/" : initial);
}

watch(target, (_, old) => {
  if (old) void api.closeFiles(old);
  recent.value = [];
  bookmarks.value = [];
  if (target.value && !target.value.startsWith("quick:")) {
    try {
      const list: unknown = JSON.parse(localStorage.getItem(bookmarkKey()) ?? "[]");
      if (Array.isArray(list)) bookmarks.value = list.filter(p=>typeof p === "string" && p.startsWith("/"));
    } catch { /* Ignore invalid local preferences. */ }
  }
  if (props.session?.mapping) mapping.value = { ...props.session.mapping };
  switchBrowser(false, props.session?.filePath);
}, { immediate: true });

async function run(action: () => Promise<unknown>) {
  try {
    await action();
  } catch (error) {
    toasts.error(error);
  }
  await refresh();
}

function activate(entry: FileEntry) {
  if (entry.unreadable) return;
  if (entry.isDir) void go(entry.path);
  else if (!sshOnly.value) editing.value = entry;
}

function askName(kind: "newFolder" | "newFile" | "rename", entry?: FileEntry) {
  if (!path.value) return;
  newName.value = entry?.name ?? "";
  naming.value = { kind, entry };
}
async function submitName() {
  const task = naming.value;
  if (!task || !newName.value) return;
  naming.value = null;
  await run(() =>
    task.kind === "rename"
      ? api.renameFile(target.value, task.entry!.path, newName.value)
      : (task.kind === "newFolder" ? api.createDir : api.createFile)(target.value, path.value, newName.value),
  );
}

async function submitDelete() {
  const paths = deleting.value.map((e) => e.path);
  deleting.value = [];
  await run(() => api.deleteFiles(target.value, paths));
}

function askMode(entry: FileEntry) {
  mode.value = entry.mode ?? 0o644;
  modeOf.value = entry;
}
async function submitMode() {
  const entry = modeOf.value!;
  modeOf.value = null;
  await run(() => api.chmod(target.value, entry.path, mode.value));
}

function upload(sources: string[]) {
  if (sshOnly.value || !path.value || failure.value) return;
  for (const source of sources) {
    void transfers.start({ target: target.value, upload: true, source, targetDir: path.value });
  }
}
const preparing = ref(false);
async function saveUpload() {
  const host = target.value, dir = path.value;
  if (preparing.value || !dir || sshOnly.value || host.startsWith("quick:")) return;
  preparing.value = true;
  ui.jobs++;
  try {
    const source = await pick({ directory: false, multiple: false, title: t("pro.savedUpload") });
    if (!source || !data.vault?.unlocked || target.value !== host || path.value !== dir) return;
    const id = await api.saveUpload(host, source, dir);
    transfers.trackUpload(id, host, source, dir);
    toasts.success(t("pro.savedDownloadHint"));
  } catch (e) { toasts.error(e); }
  finally { ui.jobs--; preparing.value = false; }
}
async function pickUpload(directory: boolean) {
  if (!path.value) return;
  const sources = await pick({ multiple: true, directory });
  if (sources) upload(sources);
}
async function uploadPicked(event: Event) {
  if (sshOnly.value || !path.value || failure.value) return;
  // Staging can outlive navigation. Bind the upload to the original host and folder.
  const destination = { target: target.value, targetDir: path.value };
  const element = event.target as HTMLInputElement;
  const files = [...(element.files ?? [])];
  element.value = "";
  for (const file of files) {
    const staged = crypto.randomUUID();
    try {
      const source = await api.stageUpload(staged, file);
      void transfers.start({ ...destination, upload: true, source, staged });
    } catch (e) {
      toasts.error(e);
    }
  }
}
async function saveDownload(item: FileEntry) {
  const host = target.value;
  try {
    const dir = await pick({ directory: true });
    if (!dir || !data.vault?.unlocked) return;
    await api.saveDownload(host, item.path, dir);
    toasts.success(t("pro.savedDownloadHint"));
  } catch (e) { toasts.error(e); }
}

async function download(items: FileEntry[]) {
  if (dual.value) return local.value?.download(items.map(e => e.path));
  const host = target.value;
  const targetDir = ui.info.mobile ? await api.downloadDir() : await pick({ directory: true });
  if (!targetDir) return;
  for (const item of items) void transfers.start({ target: host, upload: false, source: item.path, targetDir });
}

function openTerminal() {
  if (!path.value) return;
  const title = props.session?.title ?? picker.value?.nameOf(target.value) ?? "";
  sessions.open(target.value, title, { startDir: path.value });
  ui.view = "terminal";
}

const date = dateFormat({ dateStyle: "medium", timeStyle: "short" });
const formatDate = (seconds: number | null) => (seconds === null ? "" : date.format(seconds * 1000));

const stops: (() => void)[] = [];
onMounted(async () => {
  stops.push(
    transfers.onFinished((done) => {
      if (done.upload && done.target === target.value && done.targetDir === path.value) void refresh();
    }),
  );
  if (props.session || !isTauri()) return;
  stops.push(
    await getCurrentWebview().onDragDropEvent(({ payload }) => {
      const usable = !dual.value && ui.view === "files" && path.value !== "" && !sshOnly.value && !failure.value;
      dropping.value = usable && (payload.type === "enter" || payload.type === "over");
      if (usable && payload.type === "drop") upload(payload.paths);
    }),
  );
});
onBeforeUnmount(() => {
  request++;
  stops.forEach((stop) => stop());
  if (target.value) void api.closeFiles(target.value);
});
</script>

<template>
  <div class="relative flex h-full flex-col" :class="{ dock: session, dual }">
    <header class="flex shrink-0 flex-wrap items-center gap-2 border-b border-line p-3">
      <TargetSelect v-if="!session" ref="picker" v-model="target" />
      <TransferSettings v-if="!session" />
      <template v-if="target">
        <button v-if="session" class="icon-btn tree-toggle aria-pressed:text-accent!" :title="$t('dock.tree')" :aria-pressed="treeOpen" @click="treeOpen = !treeOpen"><FolderTree :size="16" /></button>
        <button class="icon-btn" :title="$t('files.up')" :aria-label="$t('files.up')" :disabled="path === '/'" @click="go(parentPath(path))"><ArrowUp :size="17" /></button>
        <button class="icon-btn" :title="$t('files.refresh')" :aria-label="$t('files.refresh')" @click="refresh"><RotateCw :size="16" :class="{ 'animate-spin': loading }" /></button>
        <button v-if="session" class="icon-btn" :title="$t('dock.home')" @click="go('')"><House :size="15" /></button>
        <form class="min-w-40 flex-1" @submit.prevent="go(typedPath)"><input v-model="typedPath" class="q-input font-mono text-xs!" :aria-label="$t('files.path')" spellcheck="false" autocapitalize="off" /></form>
        <input v-if="session" v-model="filter" type="search" class="q-input w-24!" :placeholder="$t('ops.filter')" :aria-label="$t('ops.filter')" />
        <button class="icon-btn" :title="$t('files.hidden')" :aria-label="$t('files.hidden')" :aria-pressed="showHidden" @click="showHidden = !showHidden"><component :is="showHidden ? Eye : EyeOff" :size="17" /></button>
        <template v-if="!sshOnly && path && !failure">
          <button v-if="!session && !ui.info.mobile" class="q-btn aria-pressed:text-accent!" :aria-pressed="dual" :title="$t('pro.paneHint')" @click="dual = !dual; highlight = dropping = false"><Columns2 :size="16" />{{ $t('pro.dual') }}</button>
          <button class="icon-btn" :title="$t('pro.places')" @click="places = true"><Star :size="15" :class="bookmarks.includes(path) ? 'fill-accent text-accent' : ''" /></button>
          <button v-if="session" class="icon-btn aria-pressed:text-accent!" :aria-pressed="!!session.mapping?.follow" :title="$t('pro.follow')" @click="links = true"><Link2 :size="15" /></button>
          <button v-if="clip" class="icon-btn text-accent!" :title="$t('pro.paste')" :disabled="working" @click="queue('paste')"><ClipboardPaste :size="16" /></button>
          <button class="icon-btn" :title="$t('files.newFile')" :aria-label="$t('files.newFile')" @click="askName('newFile')"><FilePlus :size="17" /></button>
          <button class="icon-btn" :title="$t('files.newFolder')" :aria-label="$t('files.newFolder')" @click="askName('newFolder')"><FolderPlus :size="17" /></button>
          <button class="icon-btn" :title="$t('files.terminal')" :aria-label="$t('files.terminal')" @click="openTerminal"><SquareTerminal :size="17" /></button>
          <button v-if="!dual && !ui.info.mobile" class="icon-btn" :title="$t('files.uploadFolder')" :aria-label="$t('files.uploadFolder')" @click="pickUpload(true)"><FolderUp :size="17" /></button>
          <button v-if="!ui.info.mobile && !target.startsWith('quick:')" class="icon-btn" :disabled="preparing" :title="$t('pro.savedUpload')" :aria-label="$t('pro.savedUpload')" @click="saveUpload"><Upload :size="17" /></button>
          <label v-if="ui.info.mobile" class="q-btn q-btn-primary"><FileUp :size="16" />{{ $t("files.uploadFiles") }}<input type="file" multiple class="sr-only" @change="uploadPicked" /></label>
          <button v-else-if="!dual" class="q-btn q-btn-primary" :title="$t('files.uploadFiles')" :aria-label="$t('files.uploadFiles')" @click="pickUpload(false)"><FileUp :size="16" /><span>{{ $t("files.uploadFiles") }}</span></button>
        </template>
        <button v-if="session" class="icon-btn" :title="$t('dock.hide')" :aria-label="$t('dock.hide')" @click="$emit('close')"><X :size="16" /></button>
      </template>
    </header>

    <p v-if="preparing" class="flex items-center gap-2 px-3 py-1 text-xs text-accent"><LoaderCircle class="animate-spin" :size="14" />{{ $t('pro.preparingUpload') }}</p>
    <p v-if="working" class="px-3 py-1 text-xs text-accent">{{ $t('pro.busy') }}</p>
    <div v-if="sshOnly" class="flex shrink-0 items-center justify-between gap-2 border-b border-line bg-accent/5 px-3 py-1 text-xs text-muted">
      {{ $t("files.sshOnly") }}
      <button class="shrink-0 font-medium text-accent hover:underline" @click="switchBrowser(false)">{{ $t("files.retrySftp") }}</button>
    </div>
    <EmptyState v-if="!target" class="flex-1 justify-center" :icon="FolderOpen" :title="$t('empty.files.title')" :body="$t('empty.files.body')" />
    <div v-else-if="loading && (!path || failure)" class="grid flex-1 place-items-center"><LoaderCircle :size="26" class="animate-spin text-accent" /></div>
    <div v-else-if="failure" role="alert" class="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 overflow-auto px-4 py-2 text-center text-xs text-muted" data-selectable>
      <span>{{ failure }}</span>
      <div class="flex flex-wrap justify-center gap-2">
        <button class="q-btn" @click="refresh">{{ $t('common.retry') }}</button>
        <button v-if="session && failedPath && !sshOnly && !offerSsh" class="q-btn" @click="go('')">{{ $t('pro.reopenHome') }}</button>
        <button v-if="offerSsh" class="q-btn q-btn-primary" @click="switchBrowser(true)">{{ $t('files.browseSsh') }}</button>
      </div>
    </div>
    <div v-else class="panes flex min-h-0 flex-1">
      <LocalPane v-if="dual" ref="local" :target="target" :remote="path" :remote-selection="chosen.map(e => e.path)" :hidden-files="showHidden" :loading="loading" @close="dual = false" @highlight="highlight = $event" />
      <aside v-if="session && treeOpen" class="tree w-40 shrink-0 overflow-auto border-r border-line bg-canvas/35 p-1.5">
        <button v-for="item in tree" :key="item.path" class="flex h-7 w-full items-center gap-1.5 rounded-md hover:bg-hover" :title="item.path" :class="{ 'bg-accent/10 text-accent': item.path === path }" :style="{ paddingLeft: 6 + Math.min(5,item.depth) * 11 + 'px' }" @click="go(item.path)">
          <Folder :size="13" class="shrink-0 text-warning" /><span class="truncate">{{ item.name }}</span>
        </button>
      </aside>
      <section data-pane="remote" class="flex min-h-0 min-w-0 flex-1 flex-col" :class="{ 'ring-2 ring-accent ring-inset': highlight }">
      <div v-if="dual" class="flex h-11 shrink-0 items-center gap-3 border-b border-line px-3 text-xs">
        <b class="shrink-0 text-accent">{{ $t('pro.remotePane') }}</b><span class="truncate" :title="path">{{ path }}</span>
        <span class="ml-auto truncate text-muted" :title="$t('pro.paneHint')">{{ $t('pro.paneHint') }}</span>
      </div>
      <div :ref="setBox" class="listing min-w-0 flex-1 overflow-auto" @scroll.passive="onScroll">
      <table class="w-full table-fixed border-collapse text-left" :class="{ readonly: sshOnly }" :aria-rowcount="visible.length">
        <thead class="sticky top-0 z-10 bg-surface text-xs text-muted">
          <tr class="h-9">
            <th class="w-11 pl-4"><input v-model="allSelected" type="checkbox" class="accent-(--q-accent)" :aria-label="$t('files.selectAll')" /></th>
            <th class="font-medium">{{ $t("files.name") }}</th>
            <th class="w-24 font-medium">{{ $t("files.size") }}</th>
            <th class="w-44 font-medium max-lg:hidden">{{ $t("files.modified") }}</th>
            <th class="w-28 font-medium max-lg:hidden">{{ $t("files.mode") }}</th>
            <th class="w-36 font-medium max-xl:hidden">{{ $t("files.owner") }}</th>
            <th class="w-36" />
          </tr>
        </thead>
        <tbody>
          <tr v-if="before" aria-hidden="true"><td colspan="7" class="p-0!" :style="{ height: `${before}px` }" /></tr>
          <tr v-for="entry in rows" data-row @contextmenu.prevent="options($event,entry)" :key="entry.path" class="group h-10 border-b border-line/50 transition-colors hover:bg-hover" :class="{ 'bg-accent/8': selectedSet.has(entry.path), 'opacity-50': entry.unreadable }" :title="entry.unreadable ? $t('files.unreadable') : undefined">
            <td class="pl-4"><input v-model="selected" type="checkbox" @click="selectRange(entry, $event)" class="accent-(--q-accent)" :value="entry.path" :disabled="entry.unreadable" :aria-label="entry.name" /></td>
            <td class="pr-3">
              <div class="flex items-center gap-1">
              <span v-if="dual && !entry.unreadable" class="cursor-grab touch-none py-2 text-muted" :title="$t('pro.paneHint')" @pointerdown.prevent="local?.dragRemote($event, entry.path)"><GripVertical :size="15" /></span>
              <button class="flex min-w-0 flex-1 items-center gap-2.5 text-left" :disabled="entry.unreadable || (sshOnly && !entry.isDir)" @click="selectRange(entry, $event)">
                <component :is="entry.isDir ? (entry.isLink ? FolderSymlink : Folder) : entry.isLink ? FileCode : File" :size="17" :stroke-width="1.7" class="shrink-0" :class="entry.isDir ? 'fill-accent/15 text-accent' : 'text-muted'" />
                <span class="truncate">{{ entry.name }}</span>
              </button>
              </div>
            </td>
            <td class="text-xs text-muted tabular-nums">{{ entry.isDir ? "" : formatBytes(entry.size) }}</td>
            <td class="truncate text-xs text-muted tabular-nums max-lg:hidden">{{ formatDate(entry.modified) }}</td>
            <td class="font-mono text-[11.5px] text-muted max-lg:hidden">{{ entry.mode === null ? "" : formatMode(entry.mode) }}</td>
            <td class="truncate text-xs text-muted max-xl:hidden">{{ entry.owner }}:{{ entry.group }}</td>
            <td>
              <div v-if="!sshOnly && !entry.unreadable" class="flex justify-end pr-2 transition-opacity md:opacity-0 md:group-focus-within:opacity-100 md:group-hover:opacity-100">
                <button class="icon-btn" :title="$t('files.download')" :aria-label="$t('files.download')" @click="download([entry])"><Download :size="15" /></button>
                <button class="icon-btn" :title="$t('files.rename')" :aria-label="$t('files.rename')" @click="askName('rename', entry)"><Pencil :size="14" /></button>
                <button class="icon-btn" :title="$t('files.permissions')" :aria-label="$t('files.permissions')" @click="askMode(entry)"><ShieldEllipsis :size="15" /></button>
                <button class="icon-btn hover:text-danger!" :title="$t('common.delete')" :aria-label="$t('common.delete')" @click="deleting = [entry]"><Trash2 :size="15" /></button>
              </div>
            </td>
          </tr>
          <tr v-if="after" aria-hidden="true"><td colspan="7" class="p-0!" :style="{ height: `${after}px` }" /></tr>
        </tbody>
      </table>
      <p v-if="!visible.length && !loading" class="py-20 text-center text-muted">{{ $t("files.empty") }}</p>
      </div>
      </section>
    </div>

    <div v-if="!sshOnly && !failure && chosen.length" class="flex shrink-0 items-center gap-2 border-t border-line bg-surface px-4 py-2">
      <span class="mr-auto">{{ $t("files.selected", { n: chosen.length }) }}</span>
      <button v-if="!dual" class="q-btn" @click="download(chosen)"><Download :size="15" />{{ $t("files.download") }}</button>
      <button class="q-btn text-danger!" @click="deleting = chosen"><Trash2 :size="15" />{{ $t("common.delete") }}</button>
    </div>
    <PendingDownloads v-if="!session && !ui.info.mobile" />
    <TransferPanel v-if="!session" />
    <button v-else-if="transfers.active.length" class="shrink-0 border-t border-line p-1 text-xs text-accent" @click="ui.view = 'files'">{{ $t('transfers.title') }} · {{ transfers.active.length }} ↗</button>

    <div v-if="dropping" class="pointer-events-none absolute inset-3 z-20 grid place-items-center rounded-2xl border-2 border-dashed border-accent bg-surface/85 backdrop-blur-sm">
      <p class="flex items-center gap-3 text-base font-medium"><Upload :size="22" class="text-accent" />{{ $t("files.dropHere") }}</p>
    </div>

    <PopupMenu v-if="menu" :x="menu.x" :y="menu.y" @close="menu = undefined">
      <button @click="capture('copy')">{{ $t('pro.copy') }} · {{ chosen.length }}</button>
      <button @click="capture('move')">{{ $t('pro.move') }}</button>
      <button v-if="clip" @click="queue('paste')">{{ $t('pro.paste') }}</button>
      <button @click="download(chosen)">{{ $t('files.download') }}</button>
      <button v-if="!ui.info.mobile && !target.startsWith('quick:') && chosen.length === 1 && !menu.entry.isDir && !menu.entry.isLink" :title="$t('pro.savedDownloadHint')" @click="saveDownload(menu.entry)">{{ $t('pro.savedDownload') }}</button>
      <button @click="queue('pack')">{{ $t('pro.pack') }}</button>
      <button v-if="chosen.length === 1 && /\.(tar\.gz|tgz)$/i.test(menu.entry.name)" @click="queue('extract')">{{ $t('pro.extract') }}</button>
      <button v-if="chosen.length === 1" @click="askName('rename',menu.entry)">{{ $t('files.rename') }}</button>
      <button v-if="chosen.length === 1" @click="askMode(menu.entry)">{{ $t('files.permissions') }}</button>
      <button class="text-danger" @click="deleting = chosen">{{ $t('common.delete') }}</button>
    </PopupMenu>
    <AppDialog :open="!!task" :title="$t('pro.' + (task?.action ?? 'copy'))" :description="$t('pro.confirmFiles')" @update:open="task = undefined">
      <pre class="max-h-48 overflow-auto text-xs">{{ task?.paths.join('\n') }}</pre><p class="mt-2 break-all text-accent">→ {{ task?.dir }}</p>
      <template #footer><button class="q-btn" @click="task = undefined">{{ $t('common.cancel') }}</button><button class="q-btn q-btn-primary" @click="apply">{{ $t('common.continue') }}</button></template>
    </AppDialog>
    <AppDialog v-model:open="places" :title="$t('pro.places')">
      <button class="q-btn mb-3" @click="star"><Star :size="14" :class="{'fill-accent':bookmarks.includes(path)}" />{{ path }}</button>
      <section v-for="(list,key) in { 'hosts.favorites':bookmarks, 'pro.recent':recent }" :key="key" class="mt-2"><h3 class="text-xs text-muted">{{ $t(key) }}</h3>
        <button v-for="p in list" :key="p" class="block w-full truncate rounded-lg p-2 text-left font-mono text-xs hover:bg-hover" @click="places=false; go(p)">{{ p }}</button>
      </section>
    </AppDialog>
    <AppDialog v-model:open="links" :title="$t('pro.follow')" :description="$t('pro.syncHint')">
      <div class="grid gap-3"><label><input v-model="mapping.follow" type="checkbox" /> SSH → SFTP (OSC 7)</label>
        <label>SSH<input v-model="mapping.shell" class="q-input" /></label><label>SFTP<input v-model="mapping.files" class="q-input" /></label>
        <button class="q-btn" @click="stage">{{ $t('pro.stageDir') }}</button></div>
      <template #footer><button class="q-btn q-btn-primary" @click="follow">{{ $t('common.save') }}</button></template>
    </AppDialog>
    <FileEditor v-if="editorUsed" :target="target" :file="editing" @close="editing = null" @saved="refresh" />
    <AppDialog :open="!!naming" width="420px" :title="$t(`files.${naming?.kind ?? 'rename'}`)" @update:open="naming = null">
      <form id="name-form" @submit.prevent="submitName"><Field :label="$t('files.name')"><input v-model="newName" class="q-input" required autofocus spellcheck="false" /></Field></form>
      <template #footer>
        <button class="q-btn" @click="naming = null">{{ $t("common.cancel") }}</button>
        <button class="q-btn q-btn-primary" type="submit" form="name-form">{{ $t("common.save") }}</button>
      </template>
    </AppDialog>
    <AppDialog :open="!!modeOf" width="420px" :title="$t('files.permissions')" :description="modeOf?.name" @update:open="modeOf = null">
      <table class="w-full text-center">
        <thead class="text-xs text-muted"><tr class="h-8"><th /><th v-for="right in ['read', 'write', 'execute']" :key="right" class="font-medium">{{ $t(`files.${right}`) }}</th></tr></thead>
        <tbody>
          <tr v-for="(role, row) in ['ownerRole', 'groupRole', 'otherRole']" :key="role" class="h-9">
            <th class="text-left font-normal">{{ $t(`files.${role}`) }}</th>
            <td v-for="bit in [4, 2, 1]" :key="bit"><input type="checkbox" class="size-4 accent-(--q-accent)" :aria-label="`${$t(`files.${role}`)} ${bit}`" :checked="!!(mode & (bit << (6 - row * 3)))" @change="mode ^= bit << (6 - row * 3)" /></td>
          </tr>
        </tbody>
      </table>
      <p class="mt-3 text-center font-mono text-muted">{{ mode.toString(8).padStart(3, "0") }} {{ formatMode(mode) }}</p>
      <template #footer>
        <button class="q-btn" @click="modeOf = null">{{ $t("common.cancel") }}</button>
        <button class="q-btn q-btn-primary" @click="submitMode">{{ $t("common.save") }}</button>
      </template>
    </AppDialog>
    <AppDialog :open="!!deleting.length" width="420px" :title="$t('files.deleteTitle', { n: deleting.length })" :description="$t('files.deleteBody')" @update:open="deleting = []">
      <p class="max-h-32 overflow-y-auto font-mono text-xs leading-relaxed break-all text-muted">{{ deleting.map((e) => e.name).join("\n") }}</p>
      <template #footer>
        <button class="q-btn" @click="deleting = []">{{ $t("common.cancel") }}</button>
        <button class="q-btn border-transparent! bg-danger! text-white!" @click="submitDelete">{{ $t("common.delete") }}</button>
      </template>
    </AppDialog>
  </div>
</template>

<style scoped>
.dual { container-type: inline-size; }
.dual .listing { container-type: inline-size; }
.dual :is(th,td):is(:nth-child(4), :nth-child(5), :nth-child(6)) { display: none; }
.dual th:nth-child(3) { width: 72px; }
@container (max-width: 760px) { .dual .panes { flex-direction: column; } }
@container (max-width: 495px) { .dual .listing :is(th,td):last-child { display: none; } }
.readonly :is(th,td):not(:nth-child(2)) { display: none; }
.readonly :is(th,td):nth-child(2) { padding-left: 1rem; }
.dock { container-type: inline-size; font-size: 12px; }
.dock header { padding: 6px 8px; gap: 4px; flex-wrap: nowrap; overflow-x: auto; }
.dock .q-input, .dock .q-btn, .dock .icon-btn { height: 28px; border-radius: 7px; font-size: 12px; }
.dock .icon-btn { width: 28px; flex-shrink: 0; }
.dock form { min-width: 110px; }
.dock tr { height: 32px; }
.dock .listing { container-type: inline-size; }
@container (max-width: 679px) { .dock .tree, .dock .tree-toggle { display: none; } }
@container (max-width: 570px) {
  .dock header { gap: 2px; padding-inline: 4px; }
  .dock header .q-btn { width: 28px; padding: 0; flex-shrink: 0; }
  .dock header .q-btn span { display: none; }
  .dock form { min-width: 64px; }
  .dock header .icon-btn { width: 25px; }
}
.dock th:nth-child(3) { width: 75px; }
.dock th:nth-child(4) { width: 145px; }
.dock th:nth-child(6) { width: 108px; }
.dock th:last-child { width: 124px; }
@container (max-width: 790px) { .dock :is(th,td):nth-child(6) { display: none; } }
@container (max-width: 680px) { .dock :is(th,td):nth-child(5), .dock [type=search] { display: none; } }
@container (max-width: 555px) { .dock :is(th,td):nth-child(4) { display: none; } }
</style>
