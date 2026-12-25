<script setup lang="ts">
import { CornerDownLeft, Lock, Palette, Pencil, Plus, Search, Server, Settings, TerminalSquare, Trash2 } from "@lucide/vue";
import { DialogContent, DialogDescription, DialogOverlay, DialogPortal, DialogRoot, DialogTitle } from "reka-ui";
import { computed, nextTick, ref, watch, type Component } from "vue";
import { useI18n } from "vue-i18n";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { api, type Snippet } from "@/lib/api";
import { navItems } from "@/components/shell/nav";
import { matchesHost, useDataStore } from "@/stores/data";
import { useSessionStore } from "@/stores/sessions";
import { useSettingsStore } from "@/stores/settings";
import { useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

interface Item {
  id: string;
  icon: Component;
  title: string;
  detail?: string;
  snippet?: Snippet;
  run: () => unknown;
}

const { t } = useI18n();
const ui = useUiStore();
const data = useDataStore();
const sessions = useSessionStore();
const settings = useSettingsStore();
const toasts = useToastStore();
const query = ref("");
const index = ref(0);
const list = ref<HTMLElement>();
const editing = ref<Snippet | null>(null);
const active = computed(() => sessions.items.find((s) => s.id === sessions.activeId && s.status === "open"));

const groups = computed(() => {
  const q = query.value.trim().toLowerCase();
  const hit = (...texts: string[]) => q.split(/\s+/).every((word) => texts.join(" ").toLowerCase().includes(word));
  const hosts: Item[] = data.hosts.filter((h) => matchesHost(h, q)).slice(0, 8).map((h) => ({
    id: h.id, icon: Server, title: h.name, detail: `${h.username}@${h.address}`,
    run: () => { sessions.openHost(h); ui.view = "terminal"; },
  }));
  const snippets: Item[] = data.snippets.filter((s) => hit(s.title, s.command)).slice(0, 12).map((s) => ({
    id: s.id, icon: TerminalSquare, title: s.title, detail: s.command, snippet: s,
    run: () => {
      if (!active.value) return toasts.error({ code: "", message: t("palette.needSession") });
      ui.view = "terminal";
      // Pasted without Enter, so the user can check it before running it.
      sessions.paste(active.value.id, s.command);
    },
  }));
  const actions: Item[] = [
    ...navItems.map((n) => ({ id: n.id, icon: n.icon, title: t(`nav.${n.id}`), run: () => (ui.view = n.id) })),
    { id: "settings", icon: Settings, title: t("nav.settings"), run: () => (ui.settingsOpen = true) },
    { id: "snippet", icon: Plus, title: t("palette.addSnippet"), run: () => edit({ id: "", title: "", command: "" }) },
    ...(data.vault?.mode === "password" ? [{ id: "lock", icon: Lock, title: t("vault.lockNow"), run: async () => data.applyVault(await api.vaultLock()) }] : []),
    ...settings.themes.map((theme) => ({ id: theme.id, icon: Palette, title: `${t("palette.theme")}: ${theme.name}`, run: () => { settings.values.theme = theme.id; settings.values.colors = {}; } })),
  ].filter((a) => hit(a.title, a.id)).slice(0, q ? 12 : 7);
  return [{ name: "hosts", items: hosts }, { name: "snippets", items: snippets }, { name: "actions", items: actions }].filter((g) => g.items.length);
});
const flat = computed(() => groups.value.flatMap((g) => g.items));

watch(query, () => (index.value = 0));
watch(() => ui.paletteOpen, (isOpen) => {
  if (!isOpen) return;
  query.value = "";
  index.value = 0;
});

function choose(item: Item | undefined) {
  if (!item) return;
  ui.paletteOpen = false;
  // Let the dialog hand focus back first, or it would steal it from the target.
  setTimeout(() => void item.run(), 0);
}
async function move(step: number) {
  index.value = (index.value + step + flat.value.length) % Math.max(1, flat.value.length);
  await nextTick();
  list.value?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
}

function edit(snippet: Snippet) {
  ui.paletteOpen = false;
  editing.value = { ...snippet };
}
async function change(action: () => Promise<unknown>) {
  try {
    await action();
    await data.refresh();
    data.edits++;
    editing.value = null;
  } catch (e) {
    toasts.error(e);
  }
}

</script>

<template>
  <DialogRoot v-model:open="ui.paletteOpen">
    <DialogPortal>
      <DialogOverlay class="q-overlay fixed inset-0 z-40 bg-black/45" />
      <DialogContent class="fixed top-[12vh] left-1/2 z-50 flex max-h-[68vh] w-[min(94vw,620px)] -translate-x-1/2 flex-col overflow-hidden rounded-2xl border border-line bg-surface shadow-2xl">
        <DialogTitle class="sr-only">{{ $t("palette.hint") }}</DialogTitle>
        <DialogDescription class="sr-only">{{ $t("palette.hint") }}</DialogDescription>
        <div class="flex items-center gap-3 border-b border-line px-5">
          <Search :size="18" class="shrink-0 text-muted" />
          <input v-model="query" class="h-14 flex-1 bg-transparent text-[15px] outline-none" :placeholder="$t('palette.hint')" :aria-label="$t('palette.hint')" autofocus spellcheck="false" @keydown.down.prevent="move(1)" @keydown.up.prevent="move(-1)" @keydown.enter.prevent="choose(flat[index])" />
        </div>
        <div ref="list" class="min-h-0 flex-1 overflow-y-auto p-2" role="listbox">
          <p v-if="!flat.length" class="py-10 text-center text-muted">{{ $t("palette.none") }}</p>
          <section v-for="group in groups" :key="group.name">
            <h3 class="px-3 pt-3 pb-1.5 text-[11.5px] font-medium text-muted">{{ $t(`palette.${group.name}`) }}</h3>
            <div v-for="item in group.items" :key="item.id" class="group flex h-11 cursor-pointer items-center gap-3 rounded-xl px-3" :class="{ 'bg-hover': flat[index] === item }" role="option" :aria-selected="flat[index] === item" @mousemove="index = flat.indexOf(item)" @click="choose(item)">
              <component :is="item.icon" :size="17" :stroke-width="1.7" class="shrink-0" :class="flat[index] === item ? 'text-accent' : 'text-muted'" />
              <span class="shrink-0 truncate">{{ item.title }}</span>
              <span class="min-w-0 flex-1 truncate font-mono text-[11.5px] text-muted">{{ item.detail }}</span>
              <template v-if="flat[index] === item">
                <button v-if="item.snippet" class="icon-btn size-7!" :aria-label="$t('common.edit')" @click.stop="edit(item.snippet)"><Pencil :size="13" /></button>
                <CornerDownLeft :size="14" class="shrink-0 text-muted" />
              </template>
            </div>
          </section>
        </div>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>

  <AppDialog :open="!!editing" width="520px" :title="$t(editing?.id ? 'palette.editSnippet' : 'palette.addSnippet')" @update:open="editing = null">
    <form v-if="editing" id="snippet-form" class="space-y-4" @submit.prevent="change(() => api.saveSnippet(editing!))">
      <Field :label="$t('host.name')"><input v-model="editing.title" class="q-input" /></Field>
      <Field :label="$t('ops.command')"><textarea v-model="editing.command" class="q-input h-32! resize-none py-2.5 font-mono text-xs!" required spellcheck="false" /></Field>
    </form>
    <template #footer>
      <button v-if="editing?.id" class="q-btn mr-auto text-danger!" @click="change(() => api.deleteSnippet(editing!.id))"><Trash2 :size="15" />{{ $t("common.delete") }}</button>
      <button class="q-btn" @click="editing = null">{{ $t("common.cancel") }}</button>
      <button class="q-btn q-btn-primary" type="submit" form="snippet-form">{{ $t("common.save") }}</button>
    </template>
  </AppDialog>
</template>
