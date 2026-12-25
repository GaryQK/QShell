<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Play, Square, SquareTerminal } from "@lucide/vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, type BatchEvent, type BatchOutput, savedTarget, type SavedTarget as BatchTarget } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import { errorText } from "@/stores/toasts";

const data = useDataStore();
const ui = useUiStore();
const command = ref("");
const selected = ref<string[]>([]);
const hosts = computed(() => data.hosts.filter(h => !h.id.startsWith("quick:")));
const targets = computed(() => hosts.value.filter(h => selected.value.includes(h.id))
  .map(savedTarget));
const bytes = computed(() => new TextEncoder().encode(command.value).length);
const valid = computed(() => !!targets.value.length && targets.value.length <= 8 && command.value.trim() && bytes.value <= 8192 && !command.value.includes("\0"));
const endpoint = (h: BatchTarget) => `${h.username}@${h.address.includes(":") ? "["+h.address+"]" : h.address}:${h.port}`;
const preview = ref<{ targets: BatchTarget[]; command: string }>();
const signature = computed(() => JSON.stringify([command.value, targets.value]));
watch(signature, () => { preview.value = undefined; }, { flush: "sync" });
watch(hosts, list => { selected.value = selected.value.filter(id => list.some(h => h.id === id)); });
const status = ["queued", "running", "success", "failed", "cancelled"] as const;
type State = typeof status[number];
type Row = { target: BatchTarget; state: State; output?: BatchOutput; error?: string };
const rows = ref<Row[]>([]);
const lastCommand = ref("");
const active = ref("");
const stopping = ref(false);
const failure = ref("");
const count = (state: State) => rows.value.filter(r => r.state === state).length;
let disposed = false;
function stop() {
  if (!active.value) return;
  stopping.value = true;
  void api.stopMonitor(active.value).catch(e => { failure.value = errorText(e); stopping.value = false; });
}
onBeforeUnmount(() => { disposed = true; stop(); rows.value = []; command.value = lastCommand.value = ""; });
function review() {
  if (!active.value && valid.value) preview.value = { targets: targets.value.map(h => ({ ...h })), command: command.value };
}
async function run() {
  const plan = preview.value;
  if (!plan || active.value || !data.vault?.unlocked || disposed) return;
  preview.value = undefined;
  const id = "batch:" + crypto.randomUUID();
  active.value = id;
  lastCommand.value = plan.command;
  failure.value = "";
  stopping.value = false;
  rows.value = plan.targets.map(target => ({ target, state: "queued" }));
  function update({ id: host, result }: BatchEvent) {
    if (active.value !== id) return;
    // A stop can race the first registration in the native task registry.
    if (!result && stopping.value) stop();
    if (disposed) return;
    const row = rows.value.find(row => row.target.id === host);
    if (!row || !["queued", "running"].includes(row.state)) return;
    if (!result) row.state = "running";
    else if ("Ok" in result) {
      row.output = result.Ok;
      row.state = result.Ok.code === 0 ? "success" : "failed";
    } else {
      row.state = result.Err.code === "cancelled" ? "cancelled" : "failed";
      if (row.state === "failed") row.error = errorText(result.Err);
    }
  }
  ui.jobs++;
  try {
    const results = await api.batchRun(id, plan.targets, plan.command, update);
    results.forEach(update);
  } catch (e) {
    if (!disposed) failure.value = errorText(e);
    for (const row of rows.value) if (["queued", "running"].includes(row.state)) row.state = "failed";
  } finally { ui.jobs--; active.value = ""; stopping.value = false; }
}
</script>
<template>
  <section class="mx-auto min-h-0 w-full max-w-5xl flex-1 space-y-4 overflow-y-auto p-4 md:p-6">
    <header class="flex items-center gap-2 font-semibold"><SquareTerminal :size="18" class="text-accent" />{{ $t('ops.batch') }}<span class="ml-auto text-xs text-muted">{{ targets.length }} / 8</span></header>
    <p class="text-xs leading-relaxed text-muted">{{ $t('pro.batchHint') }}</p>
    <div class="grid max-h-48 gap-2 overflow-y-auto sm:grid-cols-2 lg:grid-cols-3">
      <label v-for="host in hosts" :key="host.id" class="q-card flex min-w-0 items-center gap-3 p-3" :class="{ 'border-accent! bg-accent/5': selected.includes(host.id) }">
        <input v-model="selected" type="checkbox" :value="host.id" :disabled="!!active || (selected.length >= 8 && !selected.includes(host.id))" />
        <span class="min-w-0"><strong class="block truncate">{{ host.name }}</strong><span class="block truncate font-mono text-xs text-muted" :title="endpoint(host)">{{ endpoint(host) }}</span></span>
      </label>
      <p v-if="!hosts.length" class="col-span-full text-muted">{{ $t('pro.batchEmpty') }}</p>
    </div>
    <label class="block">{{ $t('ops.command') }}<span class="float-right text-xs tabular-nums" :class="bytes > 8192 ? 'text-danger' : 'text-muted'">{{ bytes }} / 8192 B</span>
      <textarea v-model="command" class="q-input mt-2 h-auto! resize-y font-mono" rows="3" spellcheck="false" autocomplete="off" autocapitalize="off" :disabled="!!active" />
    </label>
    <div class="flex flex-wrap items-center gap-2">
      <p class="mr-auto text-xs text-warning">{{ $t('pro.batchStopHint') }}</p>
      <button v-if="active" class="q-btn text-danger!" :disabled="stopping" @click="stop"><Square :size="14" />{{ $t('pro.batchStop') }}</button>
      <button v-else class="q-btn q-btn-primary" :disabled="!valid" @click="review"><Play :size="14" />{{ $t('pro.batchReview') }}</button>
    </div>
    <p v-if="failure" role="alert" class="text-danger">{{ failure }}</p>
    <template v-if="rows.length">
      <div class="flex flex-wrap items-center gap-3 border-t border-line pt-4 text-xs" aria-live="polite">
        <span v-for="s in status" :key="s">{{ $t('pro.batch_'+s) }} <b>{{ count(s) }}</b></span>
        <button v-if="!active" class="ml-auto text-accent" @click="rows = []; lastCommand = ''; failure = ''">{{ $t('pro.clear') }}</button>
      </div>
      <pre data-selectable class="max-h-24 overflow-auto text-xs text-muted">{{ lastCommand }}</pre>
      <article v-for="row in rows" :key="row.target.id" class="q-card min-w-0 space-y-2 p-3" data-selectable>
        <header class="flex flex-wrap items-center gap-2 text-xs"><b class="break-all">{{ row.target.name }}</b><span class="break-all font-mono text-muted">{{ endpoint(row.target) }}</span>
          <span class="ml-auto" :class="row.state === 'failed' ? 'text-danger' : row.state === 'success' ? 'text-success' : 'text-muted'">{{ $t('pro.batch_'+row.state) }}</span>
          <code v-if="row.output">exit {{ row.output.code ?? '—' }}</code>
        </header>
        <p v-if="row.error" class="break-all text-danger">{{ row.error }}</p>
        <template v-for="stream in ['stdout','stderr'] as const" :key="stream">
          <div v-if="row.output?.[stream]" :class="stream === 'stderr' ? 'text-danger' : ''">
            <small>{{ stream }}</small><pre class="max-h-60 overflow-auto rounded-lg bg-hover p-3 text-xs break-all whitespace-pre-wrap">{{ row.output[stream] }}</pre>
          </div>
        </template>
        <p v-if="row.output?.truncated" class="text-xs text-warning">{{ $t('pro.batchCapped') }}</p>
      </article>
    </template>
    <AppDialog :open="!!preview" :title="$t('pro.batchReview')" :description="$t('pro.batchConfirm')" @update:open="preview = undefined">
      <div v-if="preview" class="space-y-2" data-selectable>
        <p v-for="host in preview.targets" :key="host.id" class="break-all"><b>{{ host.name }}</b> · <code>{{ endpoint(host) }}</code></p>
        <pre class="rounded-lg bg-hover p-3 break-all whitespace-pre-wrap">{{ preview.command }}</pre>
      </div>
      <template #footer>
        <button class="q-btn" @click="preview = undefined">{{ $t('common.cancel') }}</button>
        <button class="q-btn q-btn-primary" @click="run">{{ $t('pro.batchRun') }}</button>
      </template>
    </AppDialog>
  </section>
</template>
