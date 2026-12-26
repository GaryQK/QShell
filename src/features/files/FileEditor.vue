<script setup lang="ts">
import { clock, dateTime } from "@/lib/dates";
import { indentWithTab } from "@codemirror/commands";
import { openSearchPanel } from "@codemirror/search";
import { HighlightStyle, LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { Compartment, EditorState, Text } from "@codemirror/state";
import { keymap } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import { Save, Search } from "@lucide/vue";
import { basicSetup, EditorView } from "codemirror";
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { changes } from "@/lib/changes";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, toAppError, type ComposeDocument, type FileEntry } from "@/lib/api";
import { errorText, useToastStore } from "@/stores/toasts";

const props = defineProps<{
  target: string;
  file: Pick<FileEntry, "name" | "path"> | null;
  compose?: ComposeDocument;
  host?: string;
}>();
const emit = defineEmits<{ close: []; saved: [] }>();
const i18n = useI18n();
const toasts = useToastStore();
const box = ref<HTMLElement>();
const separator = new Compartment();
const lineBreak = (text: string) => text.includes("\r\n") ? "\r\n" : "\n";
const dirty = ref(false);
const ui = useUiStore();
watch(dirty, changed => { ui.dirtyEditors += changed ? 1 : -1; }, {flush:"sync"});
const compare = ref(false);
const reviewing = ref(false);
const valid = ref(false);
const issue = ref("");
let revision = "";
let identity = "";
const openedTarget = ref("");
const targetChanged = computed(() => !!props.file && props.target !== openedTarget.value);
const persistent = computed(() => !openedTarget.value.startsWith("quick:") && !targetChanged.value);
const backup = ref(false);
const incoming = ref<Awaited<ReturnType<typeof api.readText>>>();
const archiveTitle = computed(() => props.compose ? "pro.composeArchive" : "pro.fileArchive");
const snapshots = ref<{ time:string; text:string }[]>([]);
const version = ref(0);
const current = ref("");
const data = useDataStore();
const archive = ref<{time:string; text:string}[]>();
const clearing = ref(false);
const loadingHistory = ref(false);
const versions = computed(() => archive.value ?? snapshots.value);
const rows = computed(() => {
  if (incoming.value) return changes(incoming.value.text, current.value);
  const selected = versions.value[version.value]?.text ?? "";
  return archive.value ? changes(current.value, selected) : changes(selected, current.value);
});
let historyGeneration = 0;
function dismissHistory() {
  historyGeneration++;
  loadingHistory.value = clearing.value = false;
  archive.value = undefined;
  incoming.value = undefined;
}
watch(compare, open => { if (!open) dismissHistory(); }, {flush:"sync"});
watch([() => data.vault?.unlocked, targetChanged], ([unlocked, changed]) => {
  if (unlocked === false || changed) { compare.value = false; dismissHistory(); current.value = ""; asking.value = null; }
}, {flush:"sync"});
async function loadHistory(clear = false) {
  if (!view || !props.file || !revision || saving.value || loadingHistory.value
    || !persistent.value || data.vault?.unlocked === false) return;
  const generation = ++historyGeneration;
  loadingHistory.value = true;
  issue.value = "";
  try {
    const stored = props.compose
      ? await api.composeHistory(props.target, props.compose, revision, clear)
      : await api.textHistory(props.target, props.file.path, revision, clear);
    if (generation !== historyGeneration || !view) return;
    archive.value = stored.map(v => ({time:dateTime.format(v.at), text:v.text}));
    clearing.value = reviewing.value = false;
    current.value = view.state.sliceDoc();
    version.value = 0;
    compare.value = true;
  } catch (error) {
    if (generation !== historyGeneration) return;
    compare.value = false;
    if (!props.compose && toAppError(error).code === "conflict") asking.value = "conflict";
    else issue.value = toAppError(error).code === "conflict" ? i18n.t("pro.composeConflict") : errorText(error);
  } finally { if (generation === historyGeneration) loadingHistory.value = false; }
}
// Never offer a blind force-write. Rebase only on a version the user has
// inspected, and only for the same SSH peer and resolved SFTP path.
async function compareRemote() {
  if (props.compose || !props.file || !view || saving.value || loadingHistory.value || targetChanged.value) return;
  asking.value = null;
  const generation = ++historyGeneration;
  loadingHistory.value = true;
  issue.value = "";
  try {
    const latest = await api.readText(props.target, props.file.path);
    if (generation !== historyGeneration || !view) return;
    if (latest.identity !== identity) { issue.value = i18n.t("pro.fileIdentity"); return; }
    incoming.value = latest;
    current.value = view.state.sliceDoc();
    reviewing.value = false;
    compare.value = true;
  } catch (error) {
    if (generation === historyGeneration) issue.value = errorText(error);
  } finally { if (generation === historyGeneration) loadingHistory.value = false; }
}
function adoptRemote(keepDraft: boolean) {
  const latest = incoming.value;
  if (!latest || !view || targetChanged.value || view.state.sliceDoc() !== current.value) return;
  if (!keepDraft) {
    const eol = lineBreak(latest.text);
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: Text.of(latest.text.split(eol)) },
      effects: separator.reconfigure(EditorState.lineSeparator.of(eol)),
    });
  }
  revision = latest.revision;
  remember(latest.text);
  dirty.value = view.state.sliceDoc() !== latest.text;
  compare.value = false;
}
function find() { if (view) openSearchPanel(view); }
function showChanges(review = false) {
  if (!view || saving.value || loadingHistory.value || compare.value) return;
  reviewing.value = review;
  current.value=view.state.sliceDoc();
  version.value=dirty.value ? 0 : Math.min(1,snapshots.value.length-1);
  compare.value=true;
}
function restore() {
  const item=versions.value[version.value];
  if (!item || !view || loadingHistory.value || view.state.sliceDoc() !== current.value) return;
  // A historical file can use a different line ending from the open editor.
  const insert = item.text.replace(/\r?\n/g, view.state.lineBreak);
  view.dispatch({ changes:{from:0,to:view.state.doc.length,insert} });
  compare.value=false;
}
function remember(text:string) {
  snapshots.value = [{time:clock.format(Date.now()),text},...snapshots.value].slice(0,10);
}
const saving = ref(false);
const asking = ref<"discard" | "conflict" | null>(null);
let view: EditorView | undefined;


const theme = EditorView.theme({
  "&": { height: "100%", fontSize: "13px", backgroundColor: "var(--q-terminal)", color: "var(--q-text)" },
  ".cm-scroller": { fontFamily: "var(--font-mono)", lineHeight: "1.6" },
  ".cm-gutters": { backgroundColor: "transparent", color: "var(--q-muted)", border: "none" },
  ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: "color-mix(in srgb, var(--q-text) 5%, transparent)" },
  "&.cm-focused": { outline: "none" },
  ".cm-cursor": { borderLeftColor: "var(--q-accent)" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground": {
    backgroundColor: "color-mix(in srgb, var(--q-accent) 28%, transparent) !important",
  },
  ".cm-panels": { backgroundColor: "var(--q-raised)", color: "var(--q-text)" },
});
const colors = HighlightStyle.define([
  { tag: [t.keyword, t.operatorKeyword, t.modifier], color: "var(--q-accent-alt)" },
  { tag: [t.string, t.special(t.string)], color: "var(--q-success)" },
  { tag: [t.number, t.bool, t.null, t.atom], color: "var(--q-warning)" },
  { tag: [t.propertyName, t.attributeName, t.definition(t.variableName)], color: "var(--q-accent)" },
  { tag: [t.comment, t.meta], color: "var(--q-muted)", fontStyle: "italic" },
  { tag: [t.typeName, t.className, t.tagName], color: "var(--q-danger)" },
]);

watch(() => props.file, async (file, _, cleanup) => {
  let obsolete = false;
  cleanup(() => { obsolete = true; });
  openedTarget.value = props.target;
  backup.value = false;
  identity = "";
  view?.destroy();
  view = undefined;
  dismissHistory();
  snapshots.value=[];
  dirty.value=compare.value=valid.value=reviewing.value=false;
  issue.value = revision = "";
  asking.value = null;
  current.value="";
  if (!file) return;
  try {
    const loaded: { text: string; revision: string; identity?: string } = props.compose
      ? await api.readCompose(props.target, props.compose)
      : await api.readText(props.target, file.path);
    if (obsolete || props.file !== file || targetChanged.value) return;
    remember(loaded.text);
    revision = loaded.revision;
    identity = loaded.identity ?? "";
    dirty.value = false;
    await nextTick();
    if (obsolete || props.file !== file || !box.value) return;
    const language = new Compartment();
    view = new EditorView({
      doc: loaded.text,
      parent: box.value,
      extensions: [
        basicSetup, theme, syntaxHighlighting(colors), language.of([]),
        // Keep CRLF files as they are.
        separator.of(EditorState.lineSeparator.of(lineBreak(loaded.text))),
        keymap.of([indentWithTab, { key: "Mod-h", run: openSearchPanel }, { key: "Mod-s", run: () => (void save(), true) }]),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) {
            dirty.value = true;
            valid.value = false;
            issue.value = "";
          }
        }),
      ],
    });
    view.focus();
    // A missing optional highlighter must not close an already editable draft.
    const support = await LanguageDescription.matchFilename(languages, file.name)?.load().catch(() => undefined);
    if (!obsolete && support && props.file === file) view?.dispatch({ effects: language.reconfigure(support) });
  } catch (error) {
    if (obsolete || props.file !== file) return;
    toasts.error(error);
    emit("close");
  }
}, { immediate: true });
onBeforeUnmount(() => { dismissHistory(); if (dirty.value) ui.dirtyEditors--; view?.destroy(); view = undefined; });

// Both Ctrl+S and the toolbar require a preview before saving Compose.
async function checkCompose(commit: boolean) {
  if (!props.compose || targetChanged.value || !view || saving.value || loadingHistory.value || !revision) return;
  const editor = view;
  const saved = editor.state.doc;
  const text = editor.state.sliceDoc();
  if (commit && (!reviewing.value || !compare.value || current.value !== text)) return;
  compare.value = reviewing.value = false;
  issue.value = "";
  valid.value = false;
  saving.value = true;
  ui.jobs++;
  try {
    const next = await api.editCompose(props.target, props.compose, text, revision, commit);
    if (view !== editor) return;
    valid.value = editor.state.doc === saved;
    if (!commit) return;
    revision = next;
    remember(text);
    dirty.value = !valid.value;
    toasts.success(i18n.t("pro.composeSaved"));
    emit("saved");
  } catch (error) {
    if (view === editor) issue.value = toAppError(error).code === "conflict"
      ? i18n.t("pro.composeConflict") : errorText(error);
  } finally { ui.jobs--; saving.value = false; }
}

async function save() {
  if (!view || !props.file || !dirty.value || !revision || saving.value || loadingHistory.value || compare.value || asking.value
    || targetChanged.value || data.vault?.unlocked === false) return;
  if (props.compose) {
    showChanges(true);
    return;
  }
  saving.value = true;
  asking.value = null;
  const editor = view;
  const text = editor.state.sliceDoc();
  const saved = editor.state.doc;
  ui.jobs++;
  try {
    const next = await api.writeText(props.target, props.file.path, text, revision, persistent.value && backup.value);
    if (editor !== view || targetChanged.value) return;
    revision = next;
    issue.value = "";
    remember(text);
    dirty.value = view.state.doc !== saved;
    toasts.success(i18n.t("files.saved"));
    emit("saved");
  } catch (error) {
    if (editor !== view || targetChanged.value) return;
    if (toAppError(error).code === "conflict") asking.value = "conflict";
    else toasts.error(error);
  } finally {
    ui.jobs--;
    saving.value = false;
  }
}

function close() {
  if (saving.value) return;
  if (dirty.value) asking.value = "discard";
  else emit("close");
}
function discard() {
  asking.value = null;
  emit("close");
}
</script>

<template>
  <AppDialog :open="!!file" :title="compose ? [host, compose.name, file?.name].join(' · ') : file?.name ?? ''" :description="file?.path" width="960px" @update:open="close">
    <div v-if="compose" class="mb-2 flex flex-wrap items-center gap-3 text-xs">
      <span class="rounded bg-accent/10 px-2 py-1 font-mono text-accent">SSH · YAML</span>
      <span class="text-muted">{{ $t('pro.composeEditHint') }} {{ $t(target.startsWith('quick:') ? 'pro.archiveTemporary' : 'pro.archiveRetention') }}</span>
      <span v-if="saving" class="text-accent">{{ $t('pro.busy') }}</span>
      <span v-else-if="valid" class="text-success">{{ $t('pro.valid') }}</span>
    </div>
    <p v-if="targetChanged || issue" role="alert" class="mb-2 max-h-24 w-full overflow-auto whitespace-pre-wrap break-all text-xs text-danger" data-selectable>{{ targetChanged ? $t('pro.fileIdentity') : issue }}</p>
    <div class="mb-2 flex flex-wrap items-center gap-2">
      <button class="q-btn" :disabled="!snapshots.length" @click="find"><Search :size="14" />{{ $t('pro.editorFind') }}</button>
      <button class="q-btn" :disabled="saving || loadingHistory || !snapshots.length" @click="showChanges()">{{ $t('pro.diff') }} · {{ $t('pro.history') }} ({{ snapshots.length }})</button>
      <button v-if="persistent" class="q-btn" :disabled="saving || loadingHistory || !snapshots.length" @click="loadHistory()">{{ $t(loadingHistory ? 'pro.busy' : archiveTitle) }}</button>
      <label v-if="!compose && persistent" class="ml-auto flex items-center gap-2 text-xs" :title="$t('pro.fileBackupHint')">
        <input type="checkbox" v-model="backup" :disabled="saving || loadingHistory" />{{ $t('pro.fileBackup') }}
      </label>
    </div>
    <p v-if="backup && persistent" class="mb-2 text-xs text-muted">{{ $t('pro.fileBackupHint') }}</p>
    <div ref="box" class="overflow-hidden rounded-xl border border-line" :class="compose ? 'h-[49vh]' : 'h-[62vh]'" data-selectable />
    <template #footer>
      <span v-if="dirty" class="mr-auto self-center text-xs text-warning">{{ $t("files.unsaved") }}</span>
      <button v-if="compose" class="q-btn" :disabled="saving || loadingHistory || !snapshots.length" @click="checkCompose(false)">{{ $t('pro.validate') }}</button>
      <button class="q-btn q-btn-primary" :disabled="!dirty || saving || loadingHistory || targetChanged" @click="save()"><Save :size="15" />{{ $t("common.save") }}</button>
    </template>
  </AppDialog>
  <AppDialog :open="compare" width="920px" :title="$t(incoming ? 'pro.fileCompare' : archive ? archiveTitle : 'pro.diff')" @update:open="!loadingHistory && (compare=false)">
    <template v-if="archive">
      <p class="mb-3 break-all text-xs text-muted">{{ host }} · {{ file?.path }}<br />{{ $t(compose ? 'pro.archiveHelp' : 'pro.fileArchiveHelp') }}</p>
      <p v-if="!archive.length" class="text-muted">{{ $t('pro.archiveEmpty') }}</p>
      <p v-else-if="clearing" class="text-danger">{{ $t(compose ? 'pro.archiveClearWarning' : 'pro.fileClearWarning') }}</p>
      <p v-else-if="dirty" class="mb-2 text-warning">{{ $t('pro.archiveDraft') }}</p>
    </template>
    <p v-if="incoming" class="mb-3 text-sm text-warning">{{ $t('pro.fileRebaseHint') }}</p>
    <p v-else-if="reviewing" class="mb-3 break-all text-xs text-muted">{{ host }} · {{ file?.path }}<br />{{ $t('pro.composeReview') }}</p>
    <select v-else-if="versions.length && !clearing" v-model="version" class="q-input mb-3" :aria-label="$t('pro.history')"><option v-for="(item,i) in versions" :key="i" :value="i">{{ item.time }} · {{ !archive && i===0 ? $t('pro.baseline') : '#'+(versions.length-i) }}</option></select>
    <div v-if="versions.length && !clearing" class="max-h-[50vh] overflow-auto rounded-xl bg-terminal p-3 font-mono text-xs" data-selectable>
      <pre v-for="(line,i) in rows" :key="i" :class="line.startsWith('+')?'text-success':'text-danger'">{{ line }}</pre>
      <span v-if="!rows.length">—</span>
    </div>
    <template #footer>
      <button v-if="archive?.length && !clearing" class="q-btn mr-auto text-danger!" @click="clearing=true">{{ $t('pro.archiveClear') }}</button>
      <button class="q-btn" :disabled="loadingHistory" @click="clearing ? clearing=false : compare=false">{{ $t('common.cancel') }}</button>
      <template v-if="incoming">
        <button class="q-btn" @click="adoptRemote(false)">{{ $t('pro.fileReload') }}</button>
        <button class="q-btn q-btn-primary" @click="adoptRemote(true)">{{ $t('pro.fileRebase') }}</button>
      </template>
      <button v-else-if="clearing" class="q-btn text-danger!" :disabled="loadingHistory" @click="loadHistory(true)">{{ $t('pro.archiveConfirmClear') }}</button>
      <button v-else-if="reviewing" class="q-btn q-btn-primary" :disabled="!rows.length || saving" @click="checkCompose(true)">{{ $t('pro.checkAndSave') }}</button>
      <button v-else-if="versions.length" class="q-btn" :disabled="!rows.length" @click="restore">{{ $t(archive ? 'pro.archiveRestore' : 'pro.restore') }}</button>
    </template>
  </AppDialog>
  <AppDialog :open="!!asking" width="420px" :title="$t(asking === 'conflict' ? 'files.conflictTitle' : 'files.discardTitle')" :description="$t(asking === 'conflict' ? 'pro.fileConflict' : 'files.discardBody')" @update:open="asking = null">
    <template #footer>
      <button class="q-btn q-btn-primary" @click="asking = null">{{ $t("common.cancel") }}</button>
      <button v-if="asking === 'conflict'" class="q-btn" @click="compareRemote">{{ $t('pro.fileCompare') }}</button>
      <button v-else class="q-btn text-danger!" @click="discard">{{ $t("files.discard") }}</button>
    </template>
  </AppDialog>
</template>
