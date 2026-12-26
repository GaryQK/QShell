<script setup lang="ts">
import { save as pickSave } from "@tauri-apps/plugin-dialog";
import { ArrowUpCircle, Download, Keyboard, Palette, RotateCcw, ScrollText, SlidersHorizontal, Trash2, Type, Upload } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import ShortcutList from "@/components/shell/ShortcutList.vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { api, type AuditEntry, type KnownHost } from "@/lib/api";
import { exportTheme, importTheme } from "@/lib/themeFile";
import { useSettingsStore, type Settings } from "@/stores/settings";
import { useToastStore } from "@/stores/toasts";
import UpdatePanel from "./UpdatePanel.vue";
import { useUpdateStore } from "@/stores/updates";
import { useUiStore } from "@/stores/ui";
import type { Theme } from "@/themes";

const open = defineModel<boolean>("open", { required: true });
const { t, te, locale } = useI18n();
const ui = useUiStore();
const updates = useUpdateStore();
const settings = useSettingsStore();
const toasts = useToastStore();
const v = settings.values;
const tabs = [
  { id: "theme", icon: Palette }, { id: "terminal", icon: Type }, { id: "general", icon: SlidersHorizontal },
  { id: "keys", icon: Keyboard }, { id: "audit", icon: ScrollText }, { id: "updates", icon: ArrowUpCircle },
] as const;
const tab = ref<(typeof tabs)[number]["id"]>("theme");
watch(() => updates.requested, (show) => {
  if (show) {
    tab.value = "updates";
    updates.requested = false;
  }
}, { immediate: true });
const audit = ref<AuditEntry[]>([]);
const known = ref<KnownHost[]>([]);

const swatches = (theme: Theme) => [theme.terminal.red, theme.terminal.yellow, theme.terminal.green, theme.terminal.blue, theme.terminal.magenta];
const colorFields = ["background", "foreground", "cursor", "text", "accent"] as const;
const currentColor = (key: (typeof colorFields)[number]) => (key === "text" || key === "accent" ? settings.theme.ui[key] : settings.theme.terminal[key]);
const toggles: { key: keyof Settings & ("cursorBlink" | "copyOnSelect" | "rightClickPaste" | "confirmPaste") }[] = [
  { key: "cursorBlink" }, { key: "copyOnSelect" }, { key: "rightClickPaste" }, { key: "confirmPaste" },
];
const date = computed(() => new Intl.DateTimeFormat(locale.value, { dateStyle: "short", timeStyle: "medium" }));
const auditText = (kind: string) => (te(`audit.${kind.replace(".", "_")}`) ? t(`audit.${kind.replace(".", "_")}`) : kind);

watch([open, tab], async ([isOpen, current]) => {
  if (!isOpen) return;
  try {
    if (current === "audit") audit.value = await api.audit();
    if (current === "general") known.value = await api.knownHosts();
  } catch (e) {
    toasts.error(e);
  }
}, { immediate: true });

function pickTheme(id: string) {
  v.theme = id;
  v.colors = {};
}
async function readTheme(event: Event) {
  const element = event.target as HTMLInputElement;
  const file = element.files?.[0];
  element.value = "";
  if (!file) return;
  try {
    const theme = importTheme(await file.text(), file.name);
    v.customThemes.push(theme);
    pickTheme(theme.id);
  } catch {
    toasts.error({ code: "", message: t("settings.badTheme") });
  }
}
async function writeTheme() {
  const path = await pickSave({ defaultPath: `${settings.theme.name}.json`, filters: [{ name: "JSON", extensions: ["json"] }] });
  if (!path) return;
  try {
    await api.saveTextFile(path, exportTheme(settings.theme));
  } catch (e) {
    toasts.error(e);
  }
}
function removeTheme(id: string) {
  v.customThemes = v.customThemes.filter((theme) => theme.id !== id);
  if (v.theme === id) pickTheme("aurora");
}
async function forget(host: KnownHost) {
  try {
    await api.forgetHost(host.address, host.port);
    known.value = await api.knownHosts();
  } catch (e) {
    toasts.error(e);
  }
}
</script>

<template>
  <AppDialog v-model:open="open" :title="$t('nav.settings')" width="820px">
    <div class="-mx-1 mb-5 flex gap-1 overflow-x-auto" role="tablist">
      <button v-for="item in tabs" :key="item.id" class="seg" role="tab" :aria-selected="tab === item.id" @click="tab = item.id"><component :is="item.icon" :size="15" />{{ $t(`settings.${item.id}`) }}<span v-if="item.id === 'updates' && updates.available" class="size-1.5 rounded-full bg-accent" /></button>
    </div>
    <div class="min-h-[50vh]">
      <div v-if="tab === 'theme'" class="space-y-6">
        <div class="grid grid-cols-2 gap-3 sm:grid-cols-4">
          <div v-for="theme in settings.themes" :key="theme.id" class="group relative">
            <button class="theme" :aria-pressed="v.theme === theme.id" :style="{ background: theme.terminal.background, color: theme.terminal.foreground }" @click="pickTheme(theme.id)">
              <span class="flex gap-1"><i v-for="color in swatches(theme)" :key="color" class="size-3 rounded-full" :style="{ background: color }" /></span>
              <span class="mt-6 block truncate font-mono text-[11px]"><b :style="{ color: theme.terminal.green }">~</b> ls</span>
              <span class="mt-1 block truncate font-medium">{{ theme.name }}</span>
            </button>
            <button v-if="theme.id.startsWith('custom-')" class="icon-btn absolute! top-1.5 right-1.5" :aria-label="$t('common.delete')" @click="removeTheme(theme.id)"><Trash2 :size="14" /></button>
          </div>
        </div>
        <div class="flex flex-wrap gap-2">
          <label class="q-btn cursor-pointer"><Upload :size="15" />{{ $t("settings.importTheme") }}<input type="file" accept=".json,.jsonc,.itermcolors" class="sr-only" @change="readTheme" /></label>
          <button v-if="!ui.info.mobile" class="q-btn" @click="writeTheme"><Download :size="15" />{{ $t("settings.exportTheme") }}</button>
          <p class="basis-full text-xs text-muted">{{ $t("settings.themeFormats") }}</p>
        </div>
        <section>
          <div class="mb-3 flex items-center justify-between"><h3 class="font-semibold">{{ $t("settings.colors") }}</h3><button class="q-btn h-8!" :disabled="!Object.keys(v.colors).length" @click="v.colors = {}"><RotateCcw :size="14" />{{ $t("settings.reset") }}</button></div>
          <div class="grid grid-cols-2 gap-2.5 sm:grid-cols-3">
            <label v-for="key in colorFields" :key="key" class="flex h-11 cursor-pointer items-center justify-between rounded-xl border border-line px-3">{{ $t(`settings.color.${key}`) }}<input type="color" class="swatch" :value="currentColor(key)" @input="v.colors = { ...v.colors, [key]: ($event.target as HTMLInputElement).value }" /></label>
          </div>
        </section>
      </div>

      <div v-else-if="tab === 'terminal'" class="space-y-5">
        <div class="grid gap-4 sm:grid-cols-2">
          <Field :label="$t('settings.font')" :hint="$t('settings.fontHint')" class="sm:col-span-2"><input v-model.lazy="v.fontFamily" class="q-input" placeholder="JetBrains Mono" spellcheck="false" /></Field>
          <Field :label="`${$t('settings.fontSize')}: ${v.fontSize}`"><input v-model.number="v.fontSize" type="range" min="9" max="28" class="w-full accent-(--q-accent)" /></Field>
          <Field :label="`${$t('settings.lineHeight')}: ${v.lineHeight}`"><input v-model.number="v.lineHeight" type="range" min="1" max="2" step="0.05" class="w-full accent-(--q-accent)" /></Field>
          <Field :label="$t('settings.cursor')"><select v-model="v.cursorStyle" class="q-input"><option v-for="s in ['block', 'bar', 'underline']" :key="s" :value="s">{{ $t(`settings.cursorStyle.${s}`) }}</option></select></Field>
          <Field :label="$t('pro.reconnectLimit')" :hint="$t('pro.reconnectHint')" class="sm:col-span-2">
            <select v-model.number="v.reconnectAttempts" class="q-input">
              <option :value="0">{{ $t('pro.reconnectOff') }}</option>
              <option v-for="n in [1, 3, 5, 8]" :key="n" :value="n">{{ $t('pro.reconnectTimes', { n }) }}</option>
            </select>
          </Field>
          <Field :label="$t('settings.scrollback')"><select v-model.number="v.scrollback" class="q-input"><option v-for="n in [1000, 5000, 10000, 50000, 100000]" :key="n" :value="n">{{ n.toLocaleString() }}</option></select></Field>
        </div>
        <pre class="overflow-hidden rounded-xl border border-line p-4" :style="{ background: settings.theme.terminal.background, color: settings.theme.terminal.foreground, fontFamily: settings.font, fontSize: `${v.fontSize}px`, lineHeight: v.lineHeight }"><b :style="{ color: settings.theme.terminal.green }">deploy@qshell</b>:<span :style="{ color: settings.theme.terminal.blue }">~/project</span>$ docker compose up -d
<span :style="{ color: settings.theme.terminal.cyan }">[+] Running 2/2</span>  web <span :style="{ color: settings.theme.terminal.green }">Started</span>  0O 1lI</pre>
        <ul class="space-y-1">
          <li v-for="{ key } in toggles" :key="key" class="flex h-10 items-center justify-between">{{ $t(`settings.${key}`) }}<button class="switch" role="switch" :aria-checked="v[key]" :aria-label="$t(`settings.${key}`)" @click="v[key] = !v[key]" /></li>
        </ul>
      </div>

      <div v-else-if="tab === 'general'" class="space-y-6">
        <div class="grid gap-4 sm:grid-cols-2">
          <Field :label="$t('settings.language')"><select v-model="v.locale" class="q-input"><option value="auto">{{ $t("settings.system") }}</option><option value="zh-CN">简体中文</option><option value="en">English</option></select></Field>
          <Field :label="$t('settings.autoLock')" :hint="$t('settings.autoLockHint')"><select v-model.number="v.autoLock" class="q-input"><option :value="0">{{ $t("settings.neverLock") }}</option><option v-for="n in [5, 15, 30, 60]" :key="n" :value="n">{{ $t("settings.minutes", { n }) }}</option></select></Field>
        </div>
        <section>
          <h3 class="mb-2 font-semibold">{{ $t("settings.knownHosts") }}</h3>
          <p v-if="!known.length" class="text-muted">{{ $t("settings.noKnownHosts") }}</p>
          <ul class="divide-y divide-line">
            <li v-for="host in known" :key="`${host.address}:${host.port}`" class="flex items-center gap-4 py-2.5">
              <div class="min-w-0 flex-1"><p class="font-medium">{{ host.address }}:{{ host.port }}</p><p class="truncate font-mono text-[11.5px] text-muted" data-selectable>{{ host.algorithm }} {{ host.fingerprint }}</p></div>
              <button class="icon-btn hover:text-danger!" :title="$t('settings.forget')" :aria-label="$t('settings.forget')" @click="forget(host)"><Trash2 :size="15" /></button>
            </li>
          </ul>
        </section>
      </div>

      <UpdatePanel v-else-if="tab === 'updates'" />
      <ShortcutList v-else-if="tab === 'keys'" />

      <div v-else>
        <p class="mb-3 text-muted">{{ $t("settings.auditBody") }}</p>
        <ul class="divide-y divide-line">
          <li v-for="(entry, i) in audit" :key="i" class="flex items-baseline gap-4 py-2 max-sm:flex-wrap max-sm:gap-x-2"><time class="w-40 shrink-0 text-xs text-muted tabular-nums">{{ date.format(entry.at) }}</time><span class="w-40 shrink-0" :class="{ 'text-danger': entry.kind.includes('failed') || entry.kind.includes('replaced') }">{{ auditText(entry.kind) }}</span><span class="min-w-0 flex-1 truncate font-mono text-xs text-muted" data-selectable>{{ entry.subject }} {{ entry.detail }}</span></li>
        </ul>
      </div>
    </div>
  </AppDialog>
</template>

<style scoped>
.theme {
  width: 100%;
  border: 1px solid var(--color-line);
  border-radius: 14px;
  padding: 12px;
  text-align: left;
  transition: transform 0.2s var(--ease-spring), box-shadow 0.2s;
}
.theme:hover {
  transform: translateY(-2px);
}
.theme[aria-pressed="true"] {
  box-shadow: 0 0 0 2px var(--q-surface), 0 0 0 4px var(--q-accent);
}
.swatch {
  width: 28px;
  height: 28px;
  cursor: pointer;
  border: 0;
  background: none;
  padding: 0;
}
.swatch::-webkit-color-swatch-wrapper {
  padding: 0;
}
.swatch::-webkit-color-swatch {
  border: 1px solid var(--color-line);
  border-radius: 8px;
}
</style>
