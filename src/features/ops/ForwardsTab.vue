<script setup lang="ts">
import { ArrowRight, Pencil, Trash2 } from "@lucide/vue";
import { computed, reactive, ref, watch } from "vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { api, type Forward, type ForwardKind } from "@/lib/api";
import { useSessionStore } from "@/stores/sessions";
import { errorText, useToastStore } from "@/stores/toasts";

const props = defineProps<{ target: string }>();
const toasts = useToastStore();
const rules = ref<Forward[]>([]);
/** Survives switching hosts, because rules keep running in the background. */
const state = reactive<Record<string, "starting" | "on">>({});
const editing = ref<Forward | null>(null);
const error = ref("");
const kinds: ForwardKind[] = ["local", "remote", "dynamic"];
const exposed = computed(() => !!editing.value && !["127.0.0.1", "localhost", "::1", ""].includes(editing.value.bindAddress.trim()));

async function load() {
  const target = props.target;
  if (!target) return;
  const result = await api.forwards(target);
  if (target === props.target) rules.value = result;
}
watch(() => props.target, () => {
  rules.value = [];
  editing.value = null;
  void load().catch(toasts.error);
}, { immediate: true });

// Stop temporary listeners when the last tab for a quick target disappears.
const sessions = useSessionStore();
watch(() => new Set(sessions.items.map((s) => s.target)), (active, previous) => {
  for (const target of previous) {
    if (!target.startsWith("quick:") || active.has(target)) continue;
    void api.forwards(target).then(async (list) => {
      for (const rule of list) {
        await api.stopMonitor(rule.id);
        await api.deleteForward(rule.id);
      }
    }).catch(toasts.error);
  }
});

function add() {
  error.value = "";
  editing.value = { id: "", hostId: props.target, kind: "local", bindAddress: "127.0.0.1", bindPort: 8080, targetAddress: "127.0.0.1", targetPort: 80 };
}
defineExpose({ add });

async function save() {
  try {
    const rule = editing.value!;
    if (state[rule.id]) await api.stopMonitor(rule.id);
    await api.saveForward({ ...rule, bindPort: Number(rule.bindPort) || 0, targetPort: Number(rule.targetPort) || 0 });
    editing.value = null;
    await load();
  } catch (e) {
    error.value = errorText(e);
  }
}

async function toggle(rule: Forward) {
  if (state[rule.id]) return api.stopMonitor(rule.id);
  state[rule.id] = "starting";
  try {
    // Resolves when the rule stops, not when it starts.
    await api.startForward(rule.id, () => (state[rule.id] = "on"));
  } catch (e) {
    toasts.error(e);
  } finally {
    delete state[rule.id];
  }
}

async function remove(rule: Forward) {
  await api.stopMonitor(rule.id);
  await api.deleteForward(rule.id).catch(toasts.error);
  await load();
}
</script>

<template>
  <div class="min-h-0 flex-1 overflow-auto p-4 md:p-6">
    <p v-if="target.startsWith('quick:')" class="mb-4 rounded-xl border border-accent/20 bg-accent/5 p-3 text-accent">{{ $t("forwards.temporary") }}</p>
    <p v-if="!rules.length" class="py-16 text-center leading-relaxed text-muted">{{ $t("forwards.empty") }}</p>
    <ul v-else class="space-y-2">
      <li v-for="rule in rules" :key="rule.id" class="q-card flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
        <button class="switch" role="switch" :class="{ 'animate-pulse': state[rule.id] === 'starting' }" :aria-checked="!!state[rule.id]" :aria-label="$t('forwards.on')" @click="toggle(rule)" />
        <span class="w-20 shrink-0 text-xs text-muted">{{ $t(`forwards.${rule.kind}`) }}</span>
        <span class="flex min-w-0 flex-1 items-center gap-3 font-mono text-xs" data-selectable>
          <span :class="{ 'text-accent': state[rule.id] === 'on' }">{{ rule.bindAddress }}:{{ rule.bindPort }}</span>
          <ArrowRight :size="14" class="shrink-0 text-muted" />
          <span class="truncate">{{ rule.kind === "dynamic" ? "SOCKS5" : `${rule.targetAddress}:${rule.targetPort}` }}</span>
        </span>
        <button class="icon-btn" :aria-label="$t('common.edit')" @click="error = ''; editing = { ...rule }"><Pencil :size="14" /></button>
        <button class="icon-btn hover:text-danger!" :aria-label="$t('common.delete')" @click="remove(rule)"><Trash2 :size="15" /></button>
      </li>
    </ul>

    <AppDialog :open="!!editing" width="520px" :title="$t('forwards.rule')" @update:open="editing = null">
      <form v-if="editing" id="forward-form" class="grid grid-cols-3 gap-x-3 gap-y-4" @submit.prevent="save">
        <div class="col-span-3 grid grid-cols-3 gap-1 rounded-xl border border-line bg-hover p-1" role="radiogroup">
          <button v-for="kind in kinds" :key="kind" type="button" role="radio" :aria-checked="editing.kind === kind" class="h-8 rounded-lg" :class="editing.kind === kind ? 'bg-raised font-medium shadow' : 'text-muted'" @click="editing.kind = kind">{{ $t(`forwards.${kind}`) }}</button>
        </div>
        <p class="col-span-3 leading-relaxed text-muted">{{ $t(`forwards.${editing.kind}Hint`) }}</p>
        <Field :label="$t('forwards.listen')" class="col-span-2"><input v-model="editing.bindAddress" class="q-input font-mono" spellcheck="false" /></Field>
        <Field :label="$t('host.port')"><input v-model="editing.bindPort" class="q-input font-mono" type="number" min="1" max="65535" required /></Field>
        <template v-if="editing.kind !== 'dynamic'">
          <Field :label="$t('forwards.target')" class="col-span-2"><input v-model="editing.targetAddress" class="q-input font-mono" required spellcheck="false" /></Field>
          <Field :label="$t('host.port')"><input v-model="editing.targetPort" class="q-input font-mono" type="number" min="1" max="65535" required /></Field>
        </template>
        <p v-if="exposed" class="col-span-3 leading-relaxed text-warning">{{ $t("forwards.exposed") }}</p>
        <p v-if="error" class="col-span-3 text-danger" role="alert">{{ error }}</p>
      </form>
      <template #footer><button class="q-btn" @click="editing = null">{{ $t("common.cancel") }}</button><button class="q-btn q-btn-primary" type="submit" form="forward-form">{{ $t("common.save") }}</button></template>
    </AppDialog>
  </div>
</template>
