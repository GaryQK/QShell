<script setup lang="ts">
import { computed, ref } from "vue";
import { PanelsTopLeft, Trash2 } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import AppDialog from "@/components/ui/AppDialog.vue";
import { useDataStore } from "@/stores/data";
import { MAX_PANES, useSessionStore } from "@/stores/sessions";
import { useToastStore } from "@/stores/toasts";
const data = useDataStore();
const sessions = useSessionStore();
const toasts = useToastStore();
const { t } = useI18n();
const key = 'qshell.workspaces';
const open = ref(false);
const title = ref('');
const snapshot = computed(() => sessions.tabs.map(tab => sessions.panes(tab.id).flatMap(s => {
  const h = data.hosts.find(h => h.id === s.target);
  if (!h || s.container) return [];
  return [{ target: h.id, endpoint: JSON.stringify([h.username,h.address,h.port]), title:s.title, filesOpen:s.filesOpen, filePath:s.filePath }];
})).filter(group => group.length));
type Workspace = { name: string; groups: typeof snapshot.value };
const list = ref<Workspace[]>([]);
function show() {
  try {
    const values = JSON.parse(localStorage.getItem(key) ?? '[]');
    if (Array.isArray(values)) list.value = values.filter(w => w && typeof w.name === 'string' && Array.isArray(w.groups));
  } catch { list.value = []; }
  open.value = true;
}
function store(values:Workspace[]) {
  try { localStorage.setItem(key,JSON.stringify(values)); list.value=values; title.value=''; }
  catch(e){ toasts.error(e); }
}
function restore(work:Workspace) {
  for (const panes of work.groups) {
    if (!Array.isArray(panes) || panes.length>MAX_PANES || !panes.every(p => data.hosts.some(h=>h.id===p?.target && p.endpoint===JSON.stringify([h.username,h.address,h.port])))) return toasts.error(t('pro.changedHost'));
  }
  for (const panes of work.groups) {
    let tab: string | undefined;
    for (const p of panes) {
      sessions.open(p.target,p.title,{tab});
      tab ??= sessions.active!.id;
      sessions.active!.filesOpen = p.filesOpen;
      sessions.active!.filePath = p.filePath;
    }
  }
  open.value=false;
}
</script>
<template>
  <button class="icon-btn" :title="$t('pro.workspace')" :aria-label="$t('pro.workspace')" @click="show"><PanelsTopLeft :size="17" /></button>
  <AppDialog v-model:open="open" :title="$t('pro.workspace')" :description="$t('pro.wsHelp')">
    <form class="mb-4 flex gap-2" @submit.prevent="store([{name:title,groups:snapshot},...list])">
      <input v-model.trim="title" class="q-input" required :placeholder="$t('host.name')" maxlength="60" />
      <button class="q-btn q-btn-primary" :disabled="!snapshot.length || !title || list.some(w => w.name===title)">{{ $t('pro.saveWorkspace') }}</button>
    </form>
    <div v-for="w in list" :key="w.name" class="flex items-center gap-2 border-t border-line py-3">
      <div class="min-w-0 flex-1"><strong>{{ w.name }}</strong><p class="truncate text-xs text-muted">{{ w.groups.flat().map(p=>p?.title).join(' · ') }}</p></div>
      <button class="q-btn" @click="restore(w)">{{ $t('pro.restoreWorkspace') }}</button>
      <button class="icon-btn" :title="$t('common.delete')" @click="store(list.filter(item=>item!==w))"><Trash2 :size="14" /></button>
    </div>
  </AppDialog>
</template>