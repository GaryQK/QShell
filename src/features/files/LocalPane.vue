<script setup lang="ts">
import { ArrowUp, ArrowLeft, ArrowRight, FolderOpen, RotateCw, File, Folder, GripVertical } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { api, type LocalListing } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { useRowWindow } from "@/lib/useRowWindow";
import { useToastStore } from "@/stores/toasts";
import { useTransferStore } from "@/stores/transfers";

const props = defineProps<{ target: string; remote: string; remoteSelection: string[]; hiddenFiles: boolean; loading: boolean }>();
const emit = defineEmits<{ close: []; highlight: [boolean] }>();
const transfers = useTransferStore();
const toasts = useToastStore();
const listing = shallowRef<LocalListing>();
const busy = ref(false);
const filter = ref("");
const selected = ref<string[]>([]);
const blocked = computed(() => !listing.value || busy.value || props.loading);
const visible = computed(() => {
  const text = filter.value.trim().toLowerCase();
  return (listing.value?.entries ?? []).filter(e => (props.hiddenFiles || !e.name.startsWith(".")) && e.name.toLowerCase().includes(text));
});
const { setBox, rows, before, after, onScroll, toTop } = useRowWindow(() => visible.value, 40);
watch(() => listing.value?.relative, toTop, { flush: "post" });
const selectedSet = computed(() => new Set(selected.value));
const chosen = computed(() => visible.value.filter(e => selectedSet.value.has(e.name)).map(e => e.name));
const all = computed({
  get: () => visible.value.length > 0 && chosen.value.length === visible.value.length,
  set: on => { selected.value = on ? visible.value.map(e => e.name) : []; },
});
const child = (name: string) => [listing.value?.relative, name].filter(Boolean).join("/");
const location = computed(() => {
  const dir = listing.value;
  if (!dir) return "";
  const separator = dir.root.includes("\\") ? "\\" : "/";
  return dir.relative ? dir.root.replace(/[\\/]$/, "") + separator + dir.relative.replaceAll("/",separator) : dir.root;
});
const parent = computed(() => listing.value?.relative.split("/").slice(0,-1).join("/") ?? "");
let disposed = false;
let dirty = false;
async function browse(relative?: string) {
  if (busy.value || disposed) return;
  cancel();
  busy.value = true;
  try {
    const result = relative === undefined ? await api.localPick() : await api.localList(listing.value!.token, relative);
    if (disposed) {
      if (result && relative === undefined) void api.localClose(result.token);
      return;
    }
    if (!result) return;
    if (listing.value?.token !== result.token || listing.value.relative !== result.relative) {
      filter.value = "";
      selected.value = [];
    }
    listing.value = result;
  } catch (error) { if (!disposed) toasts.error(error); }
  finally {
    busy.value = false;
    if (!listing.value) emit("close");
    else if (dirty) { dirty = false; void browse(listing.value.relative); }
  }
}
const stop = transfers.onFinished(job => {
  const local = listing.value;
  if (!local || job.upload || job.paneToken !== local.token || job.targetDir !== local.relative) return;
  if (busy.value) dirty = true;
  else void browse(local.relative);
});
onMounted(() => browse());
onBeforeUnmount(() => {
  disposed = true;
  stop();
  cancel();
  if (listing.value) void api.localClose(listing.value.token);
});

function copy(upload: boolean, sources: string[]) {
  if (blocked.value || !listing.value) return;
  const { token, relative } = listing.value;
  const targetDir = upload ? props.remote : relative;
  for (const item of sources) {
    void transfers.start({ target: props.target, upload, paneToken: token, source: upload ? child(item) : item, targetDir });
  }
}

// Native WebView file drops intercept HTML drag/drop on Windows. Use a
// pointer handle for internal copies and only accept release in the other pane.
const ghost = ref<{ x: number; y: number; upload: boolean; count: number; over: boolean }>();
let cancel = () => {};
function drag(event: PointerEvent, upload: boolean, item: string) {
  if (event.button !== 0 || blocked.value) return;
  cancel();
  const group = upload ? chosen.value : props.remoteSelection;
  const sources = group.includes(item) ? [...group] : [item];
  const over = (e: PointerEvent) => !!document.elementFromPoint(e.clientX, e.clientY)?.closest(upload ? '[data-pane="remote"]' : '[data-pane="local"]');
  function move(e: PointerEvent) {
    if (event.pointerId !== e.pointerId || (!ghost.value && Math.hypot(e.clientX-event.clientX, e.clientY-event.clientY) < 5)) return;
    ghost.value = { x: e.clientX, y: e.clientY, upload, count: sources.length, over: over(e) };
    emit("highlight", upload && ghost.value.over);
  }
  function up(e: PointerEvent) {
    if (event.pointerId !== e.pointerId) return;
    const accepted = ghost.value && over(e);
    cancel();
    if (accepted) copy(upload, sources);
  }
  function key(e: KeyboardEvent) { if (e.key === "Escape") cancel(); }
  cancel = () => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", cancel);
    window.removeEventListener("blur", cancel);
    window.removeEventListener("keydown", key);
    ghost.value = undefined;
    emit("highlight", false);
    cancel = () => {};
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", cancel);
  window.addEventListener("blur", cancel);
  window.addEventListener("keydown", key);
}
watch(() => [props.remote, props.loading, props.target], () => cancel());
defineExpose({
  dragRemote: (event: PointerEvent, path: string) => drag(event, false, path),
  download: (paths: string[]) => copy(false, paths),
});
</script>

<template>
  <section data-pane="local" class="flex min-h-0 min-w-0 flex-1 flex-col bg-canvas/35" :class="{ 'ring-2 ring-accent ring-inset': ghost?.over && !ghost.upload }">
    <div class="flex h-11 shrink-0 items-center gap-1 border-b border-line px-2">
      <b class="shrink-0 text-xs text-accent">{{ $t('pro.localPane') }}</b>
      <button class="icon-btn shrink-0" :title="$t('pro.localFolder')" :disabled="busy" @click="browse()"><FolderOpen :size="16" /></button>
      <button class="icon-btn shrink-0" :title="$t('files.up')" :disabled="busy || !listing?.relative" @click="browse(parent)"><ArrowUp :size="15" /></button>
      <span class="min-w-0 flex-1 truncate text-xs" :title="location">{{ location || $t('pro.busy') }}</span>
      <button class="icon-btn shrink-0" :title="$t('files.refresh')" :disabled="busy" @click="browse(listing?.relative)"><RotateCw :size="15" :class="{ 'animate-spin': busy }" /></button>
    </div>
    <div class="flex h-9 shrink-0 items-center gap-3 bg-surface px-4 text-xs text-muted">
      <input v-model="all" type="checkbox" class="accent-(--q-accent)" :aria-label="$t('files.selectAll')" />
      <input v-model="filter" class="min-w-0 flex-1" type="search" :placeholder="$t('ops.filter')" :aria-label="$t('ops.filter')" />
      {{ $t('files.size') }}
    </div>
    <div :ref="setBox" class="min-h-0 flex-1 overflow-auto" @scroll.passive="onScroll">
      <div v-if="before" aria-hidden="true" :style="{ height: `${before}px` }" />
      <div v-for="e in rows" :key="e.name" data-row class="flex h-10 items-center gap-2 border-b border-line/50 px-4 hover:bg-hover" :class="{ 'bg-accent/8': selectedSet.has(e.name) }">
        <input v-model="selected" type="checkbox" class="accent-(--q-accent)" :value="e.name" :aria-label="e.name" />
        <span class="cursor-grab touch-none py-2 text-muted" :title="$t('pro.paneHint')" @pointerdown.prevent="drag($event,true,e.name)"><GripVertical :size="15" /></span>
        <button class="flex min-w-0 flex-1 items-center gap-2" :title="e.name" :disabled="busy" @click="e.isDir ? browse(child(e.name)) : selected = selected.includes(e.name) ? selected.filter(n => n !== e.name) : [...selected,e.name]">
          <component :is="e.isDir ? Folder : File" :size="17" class="shrink-0" :class="e.isDir ? 'fill-accent/15 text-accent' : 'text-muted'" /><span class="truncate">{{ e.name }}</span>
        </button>
        <span v-if="!e.isDir" class="text-xs text-muted tabular-nums">{{ formatBytes(e.size) }}</span>
      </div>
      <div v-if="after" aria-hidden="true" :style="{ height: `${after}px` }" />
      <p v-if="!visible.length && !busy" class="py-8 text-center text-muted">{{ $t('files.empty') }}</p>
    </div>
  </section>
  <div class="bridge flex shrink-0 flex-col items-center justify-center gap-3 border-x border-line bg-surface p-1.5">
    <button class="q-btn flex-col px-2! py-2! h-auto!" :disabled="blocked || !chosen.length" :aria-label="$t('pro.pushFiles')" :title="$t('pro.pushFiles')" @click="copy(true,chosen)"><ArrowRight :size="17" />{{ chosen.length }}</button>
    <button class="q-btn flex-col px-2! py-2! h-auto!" :disabled="blocked || !props.remoteSelection.length" :aria-label="$t('pro.pullFiles')" :title="$t('pro.pullFiles')" @click="copy(false,props.remoteSelection)"><ArrowLeft :size="17" />{{ props.remoteSelection.length }}</button>
  </div>
  <div v-if="ghost" class="pointer-events-none fixed z-50 rounded-lg bg-accent px-3 py-2 text-xs text-white shadow-lg" :style="{ left: ghost.x + 10 + 'px', top: ghost.y + 8 + 'px' }">{{ $t(ghost.upload ? 'pro.pushFiles' : 'pro.pullFiles') }} · {{ ghost.count }}</div>
</template>

<style scoped>
@container (max-width: 760px) {
  .bridge { flex-direction: row; border-block: 1px solid var(--q-line); padding: 3px; }
  .bridge button { flex-direction: row; padding: 4px 12px !important; }
  .bridge svg { transform: rotate(90deg); }
}
</style>
