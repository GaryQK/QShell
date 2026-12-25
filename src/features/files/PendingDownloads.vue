<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { FolderClock, Play, Trash2 } from "@lucide/vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, type PendingDownload } from "@/lib/api";
import { formatBytes, parentPath } from "@/lib/format";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import { useToastStore } from "@/stores/toasts";
import { useTransferStore } from "@/stores/transfers";

const data = useDataStore();
const transfers = useTransferStore();
const ui = useUiStore();
const toasts = useToastStore();
const list = ref<PendingDownload[]>([]);
const action = ref<{ item: PendingDownload; discard: boolean }>();
const removePart = ref(false);
const busy = ref(false);
const visible = computed(() => ui.view === "files" && data.vault?.unlocked);
const pending = computed(() => list.value.filter(job => !transfers.active.some(t => t.id === job.id)));
const hostName = (id: string) => data.hosts.find(h => h.id === id)?.name ?? "—";
let generation = 0;
async function refresh() {
  const token = ++generation;
  if (!visible.value) {
    list.value = [];
    action.value = undefined;
    return;
  }
  try {
    const result = await api.pendingDownloads();
    if (token === generation) list.value = result;
  } catch (error) { if (token === generation) toasts.error(error); }
}
// Never reconnect from a watcher. Only read local records on entering Files or
// when a transfer changes state (not on each progress event).
watch([visible, () => transfers.items.map(t => t.id + t.state).join(";")], refresh, { immediate: true });
function ask(item: PendingDownload, discard: boolean) {
  removePart.value = false;
  action.value = { item, discard };
}
async function confirm() {
  if (!action.value || busy.value || !visible.value) return;
  const { item, discard } = action.value;
  action.value = undefined;
  busy.value = true;
  ui.jobs++;
  try {
    if (item.upload) {
      if (discard) await api.forgetUpload(item.id);
      else {
        await api.continueUpload(item.id);
        transfers.trackUpload(item.id, item.target, item.source, parentPath(item.destination));
      }
    } else if (discard) await api.discardDownload(item.id, removePart.value);
    else await api.continueDownload(item.id);
  } catch (e) { toasts.error(e); }
  finally { busy.value = false; ui.jobs--; await refresh(); }
}
</script>

<template>
  <section v-if="pending.length" class="max-h-40 shrink-0 overflow-auto border-t border-line bg-surface px-4 py-2">
    <h2 class="flex items-center gap-2 font-semibold"><FolderClock :size="15" class="text-accent" />{{ $t('pro.pendingDownloads') }} · {{ pending.length }}</h2>
    <div v-for="item in pending" :key="item.id" class="flex items-center gap-3 py-1.5 text-xs">
      <div class="min-w-0 flex-1">
        <p class="truncate font-medium" :title="item.source"><span class="text-accent">{{ $t(item.upload ? 'pro.uploadDirection' : 'files.download') }}</span> · {{ hostName(item.target) }} · {{ item.source }}</p>
        <p class="truncate text-muted" :title="item.destination">→ {{ item.destination }}</p>
        <p v-if="!item.available" class="text-warning">{{ $t('pro.endpointChanged') }}</p>
      </div>
      <span class="text-muted tabular-nums">{{ formatBytes(item.done) }} / {{ formatBytes(item.total) }}</span>
      <button class="q-btn" :disabled="busy || !item.available" @click="ask(item,false)"><Play :size="13" />{{ $t('pro.resume') }}</button>
      <button class="icon-btn" :disabled="busy" :title="$t('pro.forgetDownload')" :aria-label="$t('pro.forgetDownload')" @click="ask(item,true)"><Trash2 :size="14" /></button>
    </div>
    <AppDialog v-if="action" :open="true" :title="$t(action.discard ? 'pro.forgetDownload' : 'pro.resume')" :description="$t(action.item.upload ? (action.discard ? 'pro.forgetUpload' : 'pro.resumeUpload') : (action.discard ? 'pro.forgetHint' : 'pro.resumeHint'))" @update:open="action=undefined">
      <p class="break-all font-medium">{{ hostName(action.item.target) }} · {{ action.item.source }}</p>
      <p class="mb-3 break-all font-mono text-xs text-muted" data-selectable>{{ action.discard ? action.item.part : action.item.destination }}</p>
      <label v-if="action.discard && !action.item.upload" class="flex items-center gap-2 text-warning"><input v-model="removePart" type="checkbox" />{{ $t('pro.deletePart') }}</label>
      <template #footer>
        <button class="q-btn" @click="action=undefined">{{ $t('common.cancel') }}</button>
        <button class="q-btn" :class="action.discard ? 'text-danger!' : 'q-btn-primary'" @click="confirm">{{ $t(action.discard ? 'pro.forgetDownload' : 'pro.resume') }}</button>
      </template>
    </AppDialog>
  </section>
</template>
