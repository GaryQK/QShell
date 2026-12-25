<script setup lang="ts">
import { FolderOpen, Keyboard, LibraryBig, Plus, Radio, Search, Server, SquareSplitHorizontal, X } from "@lucide/vue";
import { computed, ref, useTemplateRef, watch } from "vue";
import type { Host } from "@/lib/api";
import FilesView from "@/features/files/FilesView.vue";
import PopupMenu from "@/components/ui/PopupMenu.vue";
import Workspaces from "./Workspaces.vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { useToastStore } from "@/stores/toasts";
import { useI18n } from "vue-i18n";
import HostDialog from "@/features/hosts/HostDialog.vue";
import HostLibrary from "@/features/hosts/HostLibrary.vue";
import { matchesHost, useDataStore } from "@/stores/data";
import { MAX_PANES, useSessionStore, type Session, type SessionStatus } from "@/stores/sessions";
import { useUiStore } from "@/stores/ui";
import { useWorkspaceKeys } from "./useWorkspaceKeys";
import MetricsPanel from "./MetricsPanel.vue";
import PromptDialog from "./PromptDialog.vue";
import TerminalPane from "./TerminalPane.vue";

const ui = useUiStore();
const data = useDataStore();
const sessions = useSessionStore();
const workspace = ref<HTMLElement>();
const toasts = useToastStore();
const { t } = useI18n();
const menu = ref<{x:number; y:number; tab:Session}>();
const rename = ref<Session>();
const name = ref("");
const others = ref<Session>();
// WebView2 can reserve native drag-and-drop for files. Pointer capture also
// works when the OS file-drop handler is enabled.
function startDrag(e: PointerEvent) {
  if (e.button !== 0 || (e.target as Element).closest('button')) return;
  const el=e.currentTarget as HTMLElement;
  const start=e.clientX;
  const id=el.dataset.tabId!;
  const move=(p:PointerEvent)=>{
    if (Math.abs(p.clientX-start)<6) return;
    if (!el.hasPointerCapture(p.pointerId)) el.setPointerCapture(p.pointerId);
    const hit=document.elementFromPoint(p.clientX,p.clientY)?.closest<HTMLElement>('[data-tab-id]');
    if (hit && hit!==el) sessions.reorder(id,hit.dataset.tabId!);
  };
  const stop=()=>{
    window.removeEventListener('pointermove',move);
    window.removeEventListener('pointerup',stop);
    window.removeEventListener('pointercancel',stop);
  };
  window.addEventListener('pointermove',move);
  window.addEventListener('pointerup',stop);
  window.addEventListener('pointercancel',stop);
}
const saved = ref<string[]>([]);
const savingHost = ref(false);
function askRename(tab:Session) { rename.value=tab; name.value=tab.title; }
function finishRename() { if (rename.value && name.value.trim()) rename.value.title = name.value.trim(); rename.value=undefined; }
function closeOthers() {
  if (others.value && sessions.tabs.some(s=>s.id===others.value?.id)) {
    for (const tab of sessions.tabs) if (tab.id !== others.value.id) sessions.closeTab(tab.id);
  }
  others.value=undefined;
}
async function saveQuick(tab:Session) {
  if (!tab.quickHost || savingHost.value || saved.value.includes(tab.target)) return;
  savingHost.value = true;
  try {
    await data.saveHost({ ...tab.quickHost, name:tab.title, auth:"ask", group:"", tags:[], note:"", favorite:false, proxy:"inherit", jumpHostId:null });
    saved.value.push(tab.target);
    toasts.success(t("pro.savedHost"));
  } catch(e) { toasts.error(e); }
  finally { savingHost.value=false; }
}
function dimension(key:string, initial:number, min:number,max:number) {
  const value = ref(Math.max(min,Math.min(max, Number(localStorage.getItem(key)) || initial)));
  watch(value,n=>localStorage.setItem(key,String(n)));
  return value;
}
const leftWidth = dimension("qshell.leftWidth",240,158,440);
const rightWidth = dimension("qshell.rightWidth",288,224,480);
const fileHeight = dimension("qshell.fileHeight",40,20,72);
function resize(event:PointerEvent,left:boolean) {
  const grip = event.currentTarget as HTMLElement;
  if (event.type === "pointerdown") grip.setPointerCapture(event.pointerId);
  if (!grip.hasPointerCapture(event.pointerId)) return;
  const rect=grip.parentElement!.getBoundingClientRect();
  if (left) leftWidth.value = Math.max(158,Math.min(440,event.clientX-rect.left));
  else rightWidth.value = Math.max(224,Math.min(480,rect.right-event.clientX));
}
watch(()=> [ui.view,data.vault?.unlocked],()=>{menu.value=undefined;rename.value=others.value=undefined;});
function resizeFiles(event: PointerEvent) {
  const grip = event.currentTarget as HTMLElement;
  if (event.type === "pointerdown") grip.setPointerCapture(event.pointerId);
  if (!grip.hasPointerCapture(event.pointerId) || !workspace.value) return;
  const { bottom, height } = workspace.value.getBoundingClientRect();
  fileHeight.value = Math.max(20, Math.min(72, (bottom - event.clientY) * 100 / height));
}
const query = ref("");
const dialogOpen = ref(false);
const editing = ref<Host | null>(null);
const paneRefs = useTemplateRef<InstanceType<typeof TerminalPane>[]>("paneRefs");
useWorkspaceKeys(() => edit(null), () => paneRefs.value?.find(p => p.id === sessions.activeId)?.toggleBuffer());
const visible = computed(() => data.hosts.filter((h) => matchesHost(h, query.value)));
const dot: Record<SessionStatus, string> = {
  connecting: "bg-warning animate-pulse", open: "bg-success", closed: "bg-muted", failed: "bg-danger",
};

function edit(host: Host | null) {
  editing.value = host;
  dialogOpen.value = true;
}

/** Side by side for two panes, a grid for more. Panes are only ever moved, never remounted. */
function place(session: Session) {
  const panes = sessions.panes(sessions.tabOf(session));
  const index = panes.indexOf(session);
  const columns = panes.length > 1 ? 2 : 1;
  const rows = Math.ceil(panes.length / columns);
  const last = index === panes.length - 1 && panes.length % columns === 1;
  return {
    left: `${((index % columns) * 100) / columns}%`,
    top: `${(Math.floor(index / columns) * 100) / rows}%`,
    width: `calc(${last ? 100 : 100 / columns}% - ${index % columns === 0 && !last && columns > 1 ? 1 : 0}px)`,
    height: `calc(${100 / rows}% - ${index + columns < panes.length ? 1 : 0}px)`,
  };
}

function type(session: Session, text: string) {
  if (session.status !== "open" || !data.vault?.unlocked) return;
  const tab = sessions.tabOf(session);
  const receivers = sessions.broadcast.includes(tab) ? sessions.panes(tab).map((p) => p.id) : [session.id];
  for (const pane of paneRefs.value ?? []) if (receivers.includes(pane.id)) pane.send(text);
}
</script>

<template>
  <div class="flex h-full min-h-0">
    <aside v-if="ui.hostsOpen" :style="{width:leftWidth+'px'}" class="hidden max-w-[30%] shrink-0 flex-col border-r border-line md:flex">
      <div class="flex h-13 items-center justify-between pr-3 pl-4">
        <h2 class="font-semibold">{{ $t("hosts.title") }}</h2>
        <button class="icon-btn" :title="$t('hosts.add')" :aria-label="$t('hosts.add')" @click="edit(null)"><Plus :size="17" /></button>
      </div>
      <div class="relative px-3">
        <Search :size="14" class="pointer-events-none absolute top-3 left-6 text-muted" />
        <input v-model="query" class="q-input pl-9!" :placeholder="$t('hosts.search')" :aria-label="$t('hosts.search')" />
      </div>
      <ul class="mt-3 min-h-0 flex-1 overflow-y-auto px-2 pb-3">
        <li v-for="host in visible" :key="host.id">
          <button class="flex w-full items-center gap-3 rounded-xl px-2.5 py-2 text-left transition-colors hover:bg-hover" @click="sessions.openHost(host)">
            <Server :size="16" :stroke-width="1.7" class="shrink-0 text-muted" />
            <span class="min-w-0">
              <span class="block truncate font-medium">{{ host.name }}</span>
              <span class="block truncate font-mono text-[11px] text-muted">{{ host.address }}</span>
            </span>
          </button>
        </li>
      </ul>
    </aside>

    <div v-if="ui.hostsOpen" class="hidden w-1 shrink-0 cursor-col-resize touch-none hover:bg-accent/50 md:block" :title="$t('pro.resize')" @pointerdown.prevent="resize($event,true)" @pointermove="resize($event,true)" @dblclick="leftWidth=240" />
    <section ref="workspace" class="flex min-w-0 flex-1 flex-col">
      <div v-if="sessions.tabs.length" class="flex h-11 shrink-0 items-center border-b border-line pr-2">
        <div class="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto px-2" role="tablist">
          <button class="tab" role="tab" :aria-selected="!sessions.tabId" @click="sessions.tabId = null"><LibraryBig :size="15" />{{ $t("hosts.library") }}</button>
          <div v-for="session in sessions.tabs" :key="session.id" class="tab pr-1!" :data-tab-id="session.id" @pointerdown="startDrag"
            @dblclick="askRename(session)" @contextmenu.prevent="menu={x:$event.clientX,y:$event.clientY,tab:session}" role="tab" tabindex="0" :aria-selected="sessions.tabId === session.id" @click="sessions.tabId = session.id" @keydown.enter="sessions.tabId = session.id" @mousedown.middle.prevent="sessions.closeTab(session.id)">
            <span class="size-2 shrink-0 rounded-full" :class="dot[session.status]" />
            <span class="max-w-40 truncate">{{ session.title }}</span>
            <span v-if="sessions.panes(session.id).length > 1" class="rounded bg-hover px-1 text-[10px]">{{ sessions.panes(session.id).length }}</span>
            <button class="grid size-6 place-items-center rounded-md opacity-50 hover:bg-hover hover:opacity-100" :aria-label="$t('terminal.closeTab')" @click.stop="sessions.closeTab(session.id)"><X :size="13" /></button>
          </div>
        </div>
        <Workspaces />
        <button class="icon-btn" :title="$t('keys.title') + ' (F1)'" :aria-label="$t('keys.title')" @click="ui.shortcutsOpen = true"><Keyboard :size="17" /></button>
        <template v-if="sessions.tabId">
          <button v-if="!sessions.active?.container" class="flex h-7 shrink-0 items-center gap-1.5 rounded-lg border border-line px-2 text-xs text-muted hover:bg-hover aria-pressed:border-accent/30 aria-pressed:bg-accent/10 aria-pressed:text-accent" :aria-pressed="sessions.filesOpen" :title="$t('keys.files') + ' (Ctrl+Shift+E)'" @click="sessions.toggleFiles()">
            <FolderOpen :size="14" /><span class="max-md:hidden">{{ $t(sessions.filesOpen ? 'dock.hide' : 'dock.show') }}</span><span class="md:hidden">SFTP</span>
          </button>
          <button v-if="sessions.panes(sessions.tabId).length > 1" class="icon-btn" :class="{ 'bg-warning/15! text-warning!': sessions.broadcast.includes(sessions.tabId) }" :aria-pressed="sessions.broadcast.includes(sessions.tabId)" :title="$t('terminal.broadcast')" :aria-label="$t('terminal.broadcast')" @click="sessions.toggleBroadcast(sessions.tabId)"><Radio :size="16" /></button>
          <button class="icon-btn" :disabled="sessions.panes(sessions.tabId).length >= MAX_PANES" :title="$t('terminal.split')" :aria-label="$t('terminal.split')" @click="sessions.split()"><SquareSplitHorizontal :size="16" /></button>
        </template>
      </div>
      <div class="relative min-h-0 flex-1" :class="{ 'bg-line': sessions.tabId }">
        <HostLibrary v-show="!sessions.tabId" @edit="edit" />
        <TerminalPane
          v-for="session in sessions.items"
          v-show="sessions.tabId === sessions.tabOf(session)"
          ref="paneRefs"
          :key="session.id"
          class="absolute"
          :style="place(session)"
          :session="session"
          :visible="ui.view === 'terminal' && sessions.tabId === sessions.tabOf(session)"
          :focused="sessions.activeId === session.id"
          :divided="sessions.panes(sessions.tabOf(session)).length > 1"
          @typed="type(session, $event)"
        />
      </div>
      <template v-if="sessions.filesOpen && sessions.active?.status === 'open' && !ui.keyboardOpen">
        <div role="separator" tabindex="0" aria-orientation="horizontal" :aria-label="$t('dock.resize')" :aria-valuenow="Math.round(fileHeight)" aria-valuemin="20" aria-valuemax="72"
          class="group grid h-2 shrink-0 cursor-row-resize touch-none place-items-center border-y border-line bg-surface hover:bg-accent/10"
          @pointerdown.prevent="resizeFiles" @pointermove="resizeFiles" @dblclick="fileHeight = 40"
          @keydown.up.prevent="fileHeight = Math.min(72, fileHeight + 5)" @keydown.down.prevent="fileHeight = Math.max(20, fileHeight - 5)">
          <span class="h-0.5 w-12 rounded-full bg-muted/40 group-hover:bg-accent" />
        </div>
        <div class="min-h-0 shrink-0 overflow-hidden bg-surface/70" :style="{ height: fileHeight + '%' }">
          <FilesView :key="sessions.active.id" :session="sessions.active" @close="sessions.toggleFiles()" />
        </div>
      </template>
    </section>

    <div v-if="ui.metricsOpen && sessions.tabId" class="hidden w-1 shrink-0 cursor-col-resize touch-none hover:bg-accent/50 lg:block" :title="$t('pro.resize')" @pointerdown.prevent="resize($event,false)" @pointermove="resize($event,false)" @dblclick="rightWidth=288" />
    <aside v-if="ui.metricsOpen && sessions.tabId" :style="{width:rightWidth+'px'}" class="hidden max-w-[35%] shrink-0 flex-col border-l border-line lg:flex"><MetricsPanel /></aside>

    <PopupMenu v-if="menu" :x="menu.x" :y="menu.y" @close="menu=undefined">
      <button @click="askRename(menu.tab)">{{ $t('pro.renameTab') }}</button>
      <button v-if="menu.tab.quickHost && !saved.includes(menu.tab.target)" :disabled="savingHost" @click="saveQuick(menu.tab)">{{ $t('pro.saveQuick') }}</button>
      <button @click="sessions.tabId=menu.tab.id; sessions.duplicate()">{{ $t('keys.duplicate') }}</button>
      <button v-if="sessions.tabs.length>1" @click="others=menu.tab">{{ $t('pro.closeOthers') }}</button>
      <button @click="sessions.closeTab(menu.tab.id)">{{ $t('terminal.closeTab') }}</button>
    </PopupMenu>
    <AppDialog :open="!!rename" :title="$t('pro.renameTab')" @update:open="rename=undefined">
      <form class="flex gap-2" @submit.prevent="finishRename"><input v-model="name" class="q-input" autofocus required maxlength="100"/><button class="q-btn q-btn-primary">{{ $t('common.save') }}</button></form>
    </AppDialog>
    <AppDialog :open="!!others" :title="$t('pro.closeOthers')" @update:open="others=undefined">
      <p v-for="tab in sessions.tabs.filter(s=>s.id!==others?.id)" :key="tab.id">{{ tab.title }}</p>
      <template #footer><button class="q-btn" @click="others=undefined">{{ $t('common.cancel') }}</button><button class="q-btn text-danger!" @click="closeOthers">{{ $t('pro.closeOthers') }}</button></template>
    </AppDialog>
    <HostDialog v-model:open="dialogOpen" :host="editing" />
    <PromptDialog />
  </div>
</template>

<style scoped>
.tab {
  display: flex;
  height: 32px;
  flex-shrink: 0;
  cursor: pointer;
  align-items: center;
  gap: 8px;
  border-radius: 9px;
  padding-inline: 12px;
  color: var(--q-muted);
  transition: background 0.15s, color 0.15s;
}
.tab:hover {
  background: var(--color-hover);
}
.tab[aria-selected="true"] {
  background: color-mix(in srgb, var(--q-text) 10%, transparent);
  color: var(--q-text);
}
</style>
