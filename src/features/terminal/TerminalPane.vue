<script setup lang="ts">
import "@xterm/xterm/css/xterm.css";
import { History, Send, ChevronDown, ChevronUp, LoaderCircle, RotateCw, Unplug, X } from "@lucide/vue";
import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
import { openUrl } from "@tauri-apps/plugin-opener";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { useTerminalConnection } from "./connection";
import { oscDirectory } from "@/lib/directories";
import { cleanPaste, hasSeveralLines } from "@/lib/paste";
import { useDataStore } from "@/stores/data";
import { i18n } from "@/i18n";
import { shellQuote } from "@/lib/format";
import { useSessionStore, type Session } from "@/stores/sessions";
import { useSettingsStore } from "@/stores/settings";
import { useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

const props = defineProps<{ session: Session; visible: boolean; focused: boolean; divided: boolean }>();
const ui = useUiStore();
const sessions = useSessionStore();
const settings = useSettingsStore();
const toasts = useToastStore();
const box = ref<HTMLElement>();
const searchBox = ref<HTMLInputElement>();
const restoreOpen = ref(false);
const searching = ref(false);
const query = ref("");
const matchCase = ref(false);
const regex = ref(false);
const invalid = ref(false);
const buffer = ref<HTMLTextAreaElement>();
const command = ref("");
// Never persist command input, which can include secrets.
const history = ref<string[]>([]);
const browsing = ref(false);
const suggest = ref(false);
const data = useDataStore();
const suggestions = computed(() => {
  const prefix = command.value;
  if (!suggest.value || !prefix || prefix.includes("\n")) return [];
  const pool = [...history.value].reverse().concat(data.snippets.map(s => s.command), ["docker ps", "docker compose ps", "docker compose logs", "df -h", "ls -la", "git status"]);
  return [...new Set(pool)].filter(v => v.length > prefix.length && v.startsWith(prefix) && !v.includes("\n")).slice(0,5);
});
function complete(text:string) {
  command.value = text;
  suggest.value = browsing.value = false;
  void nextTick(() => buffer.value?.focus());
}
watch(() => data.vault?.unlocked, unlocked => {
  if (!unlocked) { history.value = []; cursor = 0; draft = ""; browsing.value = false; }
});
// A mapped directory belongs only to this SSH session, even in broadcast mode.
let stagedDirectory: string | undefined;
watch(() => props.session.directoryCommand, text => {
  if (!text) return;
  props.session.directoryCommand = undefined;
  if (command.value) return toasts.error(i18n.global.t("pro.draftBusy"));
  stagedDirectory = text;
  complete(text);
});
let cursor = 0;
let draft = "";
const ctrl = ref(false);
const pasting = ref<string | null>(null);
let clipboardGeneration = 0;
let observer: ResizeObserver | undefined;

const s = settings.values;
const term = new Terminal({
  allowProposedApi: true,
  fontFamily: settings.font,
  fontSize: s.fontSize,
  lineHeight: s.lineHeight,
  cursorBlink: s.cursorBlink,
  cursorStyle: s.cursorStyle,
  scrollback: s.scrollback,
  theme: { ...settings.theme.terminal },
});
const fit = new FitAddon();
const search = new SearchAddon();
term.loadAddon(fit);
term.loadAddon(search);
term.loadAddon(new Unicode11Addon());
// Ctrl+click, so that selecting text never opens a browser by accident.
term.loadAddon(new WebLinksAddon((event, url) => {
  if ((event.ctrlKey || event.metaKey) && /^https?:/i.test(url)) void openUrl(url);
}));
term.unicode.activeVersion = "11";

const { connect, reconnect, cancel, send, resize, message, seconds, paused, idle, changed, previousDir } =
  useTerminalConnection(props.session, term, () => {
    if (props.visible && props.focused) term.focus();
  });
const restoreCommand = computed(() => previousDir.value ? "cd " + shellQuote(previousDir.value) : "");
function restoreDirectory() {
  if (!restoreOpen.value || !restoreCommand.value || props.session.status !== "open" || changed.value) return;
  send(restoreCommand.value + "\r");
  previousDir.value = "";
  restoreOpen.value = false;
  term.focus();
}
watch([() => props.session.status, () => data.vault?.unlocked, previousDir], ([status, unlocked, path]) => {
  if (status !== "open" || !unlocked || !path) restoreOpen.value = false;
  if (status !== "open" || !unlocked) { clipboardGeneration++; pasting.value = null; ctrl.value = false; }
}, { flush: "sync" });
defineExpose({ id: props.session.id, send, toggleBuffer });
const emit = defineEmits<{ typed: [data: string] }>();

term.onData((text) => {
  if (idle.value) {
    if (text === "\r") reconnect();
    return;
  }
  if (props.session.status !== "open" || data.vault?.unlocked === false) return;
  if (ctrl.value && text.length === 1) {
    ctrl.value = false;
    const code = text.toUpperCase().charCodeAt(0);
    if (code >= 64 && code <= 95) text = String.fromCharCode(code - 64);
  }
  // The view passes it on to this pane, and to the others when broadcasting.
  emit("typed", text);
});
term.onResize(({ cols, rows }) => {
  resize(cols, rows);
});
term.onSelectionChange(() => {
  if (s.copyOnSelect && term.hasSelection()) void writeText(term.getSelection());
});

function insert(text: string) {
  text = cleanPaste(text);
  if (!text || props.session.status !== "open") return;
  // Several lines may run at once in shells without bracketed paste. When typing
  // goes to other panes as well, their shells may differ from this one.
  const broadcast = sessions.broadcast.includes(sessions.tabOf(props.session));
  const guarded = term.modes.bracketedPasteMode && !broadcast;
  if (s.confirmPaste && hasSeveralLines(text) && !guarded) pasting.value = text;
  else term.paste(text);
}
/** Pastes that bypass our shortcuts, such as Shift+Insert or a middle click. */
function onNativePaste(event: ClipboardEvent) {
  event.preventDefault();
  event.stopPropagation();
  if (data.vault?.unlocked !== false) insert(event.clipboardData?.getData("text/plain") ?? "");
}
async function paste() {
  if (props.session.status !== "open") return;
  const generation = clipboardGeneration;
  try {
    const text = await readText();
    if (generation === clipboardGeneration) insert(text);
  } catch {
    // The clipboard is empty or does not hold text.
  }
}
function confirmPaste() {
  if (!pasting.value || props.session.status !== "open") return;
  const text = pasting.value;
  pasting.value = null;
  term.paste(text);
  void nextTick(() => term.focus());
}
async function copy() {
  if (!term.hasSelection()) return;
  await writeText(term.getSelection()).catch(toasts.error);
  term.clearSelection();
}
function onContextMenu() {
  if (!s.rightClickPaste) return;
  if (term.hasSelection()) void copy();
  else void paste();
}

function toggleBuffer() {
  if (!buffer.value || document.activeElement === buffer.value) term.focus();
  else buffer.value.focus();
}
function selectionToBuffer(cut: boolean) {
  if (!term.hasSelection()) {
    if (cut) emit("typed", "\x15");
    return;
  }
  command.value = term.getSelection();
  term.clearSelection();
  buffer.value?.focus();
}
function execute() {
  if (!command.value.trim() || props.session.status !== "open") return;
  const text = cleanPaste(command.value);
  if (!/^\s|password|token|passwd|secret|authorization|api[-_]?key|--password|\s-p\S/i.test(text) && history.value.at(-1) !== text) history.value.push(text);
  if (history.value.length > 100) history.value.shift();
  cursor = history.value.length;
  draft = command.value = "";
  const input = text.replace(/\r?\n/g, "\r") + "\r";
  if (text === stagedDirectory) send(input);
  else emit("typed", input);
  stagedDirectory = undefined;
}
function bufferKey(event: KeyboardEvent) {
  if (event.isComposing || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
  if (event.key === "Tab" && suggestions.value[0]) { event.preventDefault(); return complete(suggestions.value[0]); }
  if (event.key === "Escape" && suggestions.value.length) { suggest.value = false; return; }
  if (event.key === "Escape") return term.focus();
  if (event.key === "Enter") {
    event.preventDefault();
    if (!event.repeat) execute();
    return;
  }
  if (!buffer.value || !["ArrowUp", "ArrowDown"].includes(event.key)) return;
  const up = event.key === "ArrowUp";
  const { selectionStart, selectionEnd } = buffer.value;
  if ((up ? command.value.slice(0, selectionStart) : command.value.slice(selectionEnd)).includes("\n")) return;
  event.preventDefault();
  suggest.value = false;
  if (cursor === history.value.length) draft = command.value;
  cursor = Math.min(history.value.length, Math.max(0, cursor + (up ? -1 : 1)));
  command.value = history.value[cursor] ?? draft;
}
function find(back = false, incremental = false) {
  invalid.value = false;
  const options = { caseSensitive: matchCase.value, regex: regex.value, incremental };
  try {
    if (regex.value) new RegExp(query.value);
    if (back) search.findPrevious(query.value, options);
    else search.findNext(query.value, options);
  } catch { invalid.value = true; }
}
const actions: Record<string, () => void> = {
  KeyC: () => void copy(),
  KeyV: () => void paste(),
  KeyF: () => void openSearch(),
  KeyW: () => sessions.close(props.session.id),
  KeyX: () => selectionToBuffer(true),
  KeyB: () => selectionToBuffer(false),
  KeyD: () => sessions.split(),
};
term.attachCustomKeyEventHandler((event) => {
  if (event.type !== "keydown") return true;
  if (event.isComposing) return true;
  const modified = ui.info.os === "macos" ? event.metaKey && !event.ctrlKey && !event.shiftKey : event.ctrlKey && event.shiftKey;
  const action = modified && actions[event.code];
  if (!action) return true;
  event.preventDefault();
  action();
  return false;
});

async function openSearch() {
  searching.value = true;
  await nextTick();
  searchBox.value?.focus();
}
function closeSearch() {
  searching.value = false;
  search.clearDecorations();
  term.focus();
}

const keys: [string, string][] = [
  ["Esc", "\x1b"], ["Tab", "\t"], ["↑", "\x1b[A"], ["↓", "\x1b[B"], ["←", "\x1b[D"], ["→", "\x1b[C"],
  ["|", "|"], ["/", "/"], ["-", "-"], ["~", "~"], ["Home", "\x1b[H"], ["End", "\x1b[F"],
];

function refit() {
  // A hidden pane has no size, and fitting it would shrink the remote terminal.
  if (props.visible && box.value?.offsetWidth) fit.fit();
}

onMounted(() => {
  term.open(box.value!);
  term.parser.registerOscHandler(7, payload => {
    const cwd = oscDirectory(payload);
    if (cwd && !props.session.container) props.session.cwd = cwd;
    return true;
  });
  // Android's WebView draws broken glyphs with WebGL.
  if (!ui.info.mobile) try {
    const webgl = new WebglAddon();
    webgl.onContextLoss(() => webgl.dispose());
    term.loadAddon(webgl);
  } catch {
    // The default renderer takes over where WebGL is unavailable.
  }
  term.textarea?.addEventListener("focus", () => sessions.focus(props.session));
  observer = new ResizeObserver(refit);
  observer.observe(box.value!);
  refit();
  void connect();
});
onBeforeUnmount(() => {
  clipboardGeneration++;
  observer?.disconnect();
  term.dispose();
});
watch(() => [props.visible, props.focused], async ([visible, focused]) => {
  if (!visible) return;
  await nextTick();
  refit();
  if (focused && document.activeElement !== buffer.value) term.focus();
});
watch(() => sessions.input, (input) => {
  if (input?.id !== props.session.id) return;
  insert(input.text);
  void nextTick(() => term.focus());
});
watch(() => settings.theme, (theme) => (term.options.theme = { ...theme.terminal }));
watch(() => [settings.font, s.fontSize, s.lineHeight, s.cursorBlink, s.cursorStyle, s.scrollback], () => {
  Object.assign(term.options, {
    fontFamily: settings.font, fontSize: s.fontSize, lineHeight: s.lineHeight,
    cursorBlink: s.cursorBlink, cursorStyle: s.cursorStyle, scrollback: s.scrollback,
  });
  refit();
});
</script>

<template>
  <div class="flex flex-col bg-terminal" :class="{ 'opacity-75': divided && !focused }">
    <div v-if="divided" class="flex h-7 shrink-0 items-center gap-2 border-b border-line bg-surface pr-1 pl-3 text-xs" :class="focused ? 'text-accent' : 'text-muted'">
      <span class="flex-1 truncate">{{ session.title }}</span>
      <button class="icon-btn size-6!" :aria-label="$t('terminal.closePane')" @click="sessions.close(session.id)"><X :size="13" /></button>
    </div>
    <div class="relative min-h-0 flex-1 py-2 pl-3"><div ref="box" @paste.capture="onNativePaste" class="h-full" @contextmenu.prevent="onContextMenu" /></div>

    <form v-if="searching" class="q-card absolute top-3 right-2 z-10 flex max-w-[96%] items-center gap-1 bg-raised! p-1.5" @submit.prevent="find()" @keydown.esc="closeSearch">
      <input ref="searchBox" v-model="query" class="q-input h-8! w-52! min-w-0" :placeholder="$t('terminal.search')" :aria-label="$t('terminal.search')" @input="find(false, true)" :aria-invalid="invalid" :class="{ 'border-danger!': invalid }" />
      <button type="button" class="icon-btn aria-pressed:text-accent!" :aria-pressed="matchCase" :title="$t('dock.case')" @click="matchCase = !matchCase; find(false, true)">Aa</button>
      <button type="button" class="icon-btn aria-pressed:text-accent!" :aria-pressed="regex" :title="$t('dock.regex')" @click="regex = !regex; find(false, true)">.*</button>
      <button type="button" class="icon-btn" :aria-label="$t('terminal.previous')" @click="find(true)"><ChevronUp :size="16" /></button>
      <button class="icon-btn" :aria-label="$t('terminal.next')"><ChevronDown :size="16" /></button>
      <button type="button" class="icon-btn" :aria-label="$t('window.close')" @click="closeSearch"><X :size="16" /></button>
    </form>

    <div v-if="message" class="pointer-events-none absolute inset-x-0 bottom-6 z-10 flex justify-center px-4 max-md:bottom-16" role="status">
      <div class="q-card pointer-events-auto flex max-w-xl flex-wrap items-center gap-2 bg-raised! p-3">
        <LoaderCircle v-if="session.status === 'connecting' || (seconds && !paused)" :size="17" class="shrink-0 animate-spin text-accent" />
        <Unplug v-else :size="17" class="shrink-0 text-muted" />
        <span class="min-w-28 flex-1 leading-relaxed break-words" data-selectable>{{ message }}</span>
        <button v-if="seconds || session.status === 'connecting'" class="q-btn h-8!" @click="cancel">{{ $t('common.cancel') }}</button>
        <button v-if="idle && !changed" class="q-btn h-8!" @click="reconnect"><RotateCw :size="14" />{{ $t('terminal.reconnect') }}</button>
      </div>
    </div>
    <div v-if="session.status === 'open' && previousDir" class="flex shrink-0 items-center gap-2 border-t border-line bg-surface px-3 py-1 text-xs">
      <code class="min-w-0 flex-1 truncate text-muted" :title="previousDir">{{ previousDir }}</code>
      <button class="shrink-0 text-accent" @click="restoreOpen = true">{{ $t('pro.restorePath') }}</button>
      <button class="icon-btn size-6!" :aria-label="$t('window.close')" @click="previousDir = ''"><X :size="14" /></button>
    </div>
    <AppDialog v-model:open="restoreOpen" :title="$t('pro.restorePath')" :description="$t('pro.restorePathHint')">
      <pre class="rounded-lg bg-hover p-3 break-all whitespace-pre-wrap" data-selectable>{{ restoreCommand }}</pre>
      <template #footer>
        <button class="q-btn" @click="restoreOpen = false">{{ $t('common.cancel') }}</button>
        <button class="q-btn q-btn-primary" @click="restoreDirectory">{{ $t('pro.batchRun') }}</button>
      </template>
    </AppDialog>

    <AppDialog v-model:open="browsing" :title="$t('pro.history')">
      <button v-for="(line,i) in [...history].reverse()" :key="i" class="block w-full truncate rounded p-2 text-left font-mono text-xs hover:bg-hover" @click="complete(line)">{{ line }}</button>
      <template #footer><button class="q-btn" @click="history=[]; cursor=0; draft=''">{{ $t('pro.clear') }}</button></template>
    </AppDialog>
    <div v-if="session.status === 'open'" class="relative hidden shrink-0 items-end gap-1.5 border-t border-line bg-surface px-2 py-1.5 md:flex">
      <div v-if="suggestions.length" class="absolute inset-x-2 bottom-full z-10 max-h-28 overflow-auto rounded-xl border border-line bg-raised p-1 shadow-xl">
        <button v-for="line in suggestions" :key="line" class="block w-full truncate rounded px-3 py-1 text-left font-mono text-xs first:text-accent hover:bg-hover" @mousedown.prevent @click="complete(line)">{{ line }}</button>
      </div>
      <button class="icon-btn" :title="$t('pro.history')" @click="browsing=true"><History :size="15" /></button>
      <textarea ref="buffer" @input="suggest=true" @blur="suggest=false" v-model="command" :rows="Math.min(4, command.split('\n').length)" class="q-input min-w-0 flex-1 resize-none py-1.5 font-mono text-xs! leading-5 placeholder:whitespace-nowrap" :style="{ height: Math.min(4, command.split('\n').length) * 20 + 14 + 'px' }" :placeholder="$t('dock.buffer')" :aria-label="$t('dock.buffer')" spellcheck="false" @focus="sessions.focus(session)" @keydown="bufferKey" />
      <button class="icon-btn" :title="$t('keys.selection')" @click="selectionToBuffer(false)"><ChevronDown :size="16" /></button>
      <button class="q-btn q-btn-primary h-8!" :disabled="!command.trim()" @click="execute"><Send :size="14" />{{ $t('dock.send') }}</button>
    </div>
    <div v-if="focused && session.status === 'open'" class="flex shrink-0 gap-1.5 overflow-x-auto border-t border-line bg-surface p-1.5 md:hidden">
      <button class="key" :aria-pressed="ctrl" @pointerdown.prevent="ctrl = !ctrl">Ctrl</button>
      <button v-for="[label, code] in keys" :key="label" class="key" @pointerdown.prevent="emit('typed', code)">{{ label }}</button>
      <button class="key" @pointerdown.prevent="paste">{{ $t("terminal.paste") }}</button>
    </div>

    <AppDialog :open="pasting !== null" width="560px" :title="$t('terminal.pasteTitle')" :description="$t('terminal.pasteBody')" @update:open="pasting = null">
      <pre class="max-h-60 overflow-auto rounded-xl border border-line bg-terminal p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap">{{ pasting }}</pre>
      <template #footer><button class="q-btn" @click="pasting = null">{{ $t("common.cancel") }}</button><button class="q-btn q-btn-primary" @click="confirmPaste">{{ $t("terminal.paste") }}</button></template>
    </AppDialog>
  </div>
</template>

<style scoped>
.key {
  height: 36px;
  min-width: 42px;
  flex-shrink: 0;
  border-radius: 9px;
  background: var(--color-hover);
  padding-inline: 10px;
  font-family: var(--font-mono);
  font-size: 12px;
}
.key[aria-pressed="true"] {
  background: var(--q-accent);
  color: var(--q-on-accent);
}
</style>
