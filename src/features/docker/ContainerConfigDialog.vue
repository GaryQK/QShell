<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import AppDialog from "@/components/ui/AppDialog.vue";
import { dockerFor } from "@/lib/api";
import { applyConfig, configDraft, configPlan, managed, policies, type ConfigForm, type ConfigInfo } from "@/lib/containerConfig";
import { containerName, type Container } from "@/lib/docker";
import { useDataStore } from "@/stores/data";
import { useSudoStore } from "@/stores/sudo";
import { useUiStore } from "@/stores/ui";
import { useToastStore } from "@/stores/toasts";

const props = defineProps<{ target:string; host:string; source:Container }>();
const emit = defineEmits<{ close:[]; refresh:[] }>();
const { t, te } = useI18n();
const ui = useUiStore(), sudo = useSudoStore(), toast = useToastStore();
const { target, source } = props;
const name = containerName(source);
const call = dockerFor(target, useDataStore().hosts);

// Keep the full inspection (including secrets) out of the reactive view model.
let original: ConfigInfo | undefined;
let active = true;
const form = ref<ConfigForm>();
const advanced = ref(false);
const keys = ref("");
const review = shallowRef<{changes:ReturnType<typeof configPlan>["changes"]; recreate:boolean; draft:ConfigForm}>();
const loading = ref(true), busy = ref(false), error = ref("");
function explain(e:unknown) {
  // Engine diagnostics may contain the request body. Only show local validation keys.
  const key = e instanceof Error ? e.message : "";
  return t(/^config[A-Z]\w+$/.test(key) && te("pro."+key) ? "pro."+key : "pro.inspectState");
}
function clear() {
  active = false;
  original = undefined;
  review.value = form.value = undefined;
  keys.value = "";
}
onBeforeUnmount(clear);
onMounted(async () => {
  try {
    if (managed(source.Labels)) throw Error("configManaged");
    const info = await sudo.run(target, async () => active ? call<ConfigInfo>(target,"GET","/containers/"+source.Id+"/json") : undefined);
    if (!active) return;
    if (!info) { emit("close"); return; }
    if (info.Id !== source.Id || info.Name.replace(/^\//, "") !== name || (source.ImageID && source.ImageID !== info.Image)) throw Error("configStale");
    const draft = configDraft(info);
    original = info;
    form.value = draft.form;
    advanced.value = draft.advanced;
    if (draft.advanced) keys.value = info.Config.Env?.map(v => v.split("=",1)[0]).join(", ") ?? "";
  } catch (e) { if (active) error.value = explain(e); }
  finally { loading.value = false; }
});
function preview() {
  if (!original || !form.value || busy.value) return;
  error.value = "";
  try {
    const draft = Object.freeze({ ...form.value });
    const { changes, body } = configPlan(original, draft);
    review.value = { changes, recreate: !!body, draft };
  } catch (e) { error.value = explain(e); }
}
async function commit() {
  if (!original || !review.value || busy.value) return;
  busy.value = true;
  ui.jobs++;
  try {
    // A write may already have happened on error. Never replay this transaction.
    const backup = await applyConfig(call, target, original, review.value.draft, () => active);
    if (active) {
      toast.success(backup ? t("pro.configBackup", { backup }) : t("pro.configUpdated"));
      emit("close");
    }
  } catch (e) {
    if (active) {
      error.value = explain(e);
      original = review.value = form.value = undefined;
    }
  } finally {
    ui.jobs--;
    busy.value = false;
    if (active) emit("refresh");
  }
}
</script>
<template>
  <AppDialog :open="true" width="680px" :title="$t('pro.configEdit')+' · '+name" :description="props.host+' · '+source.Image" @update:open="!busy && emit('close')">
    <p v-if="loading" class="text-muted">{{ $t('pro.busy') }}</p>
    <section v-else-if="review" class="grid gap-3">
      <p class="rounded-xl p-3 leading-relaxed" :class="review.recreate ? 'bg-warning/10 text-warning' : 'bg-accent/10 text-accent'">{{ $t(review.recreate ? 'pro.configRisk' : 'pro.configInPlace') }}</p>
      <div v-for="change in review.changes" :key="change.key" class="rounded-xl border border-line p-3">
        <h3 class="mb-1 font-medium">{{ $t('pro.'+change.key) }}</h3>
        <pre v-if="change.old" class="break-all whitespace-pre-wrap text-danger">− {{ change.old }}</pre>
        <pre class="break-all whitespace-pre-wrap text-success">{{ change.key === 'configEnv' ? '' : '+ ' }}{{ change.next || '—' }}</pre>
      </div>
    </section>
    <section v-else-if="form" class="grid gap-4">
      <div class="grid gap-3 sm:grid-cols-2">
        <label>{{ $t('pro.restartPolicy') }}<select v-model="form.restart" class="q-input"><option v-for="p in policies" :key="p">{{ p }}</option></select></label>
        <label v-if="form.restart === 'on-failure'">{{ $t('pro.configRetries') }}<input v-model.number="form.retries" class="q-input" type="number" min="0" max="100000" /></label>
      </div>
      <template v-if="advanced">
        <div class="border-t border-line pt-3 text-xs text-warning">{{ $t('pro.configAdvanced') }}</div>
        <div class="grid gap-3 sm:grid-cols-2">
          <label>{{ $t('pro.configNetwork') }}<select v-model="form.network" class="q-input"><option>bridge</option><option>none</option></select></label>
          <label>{{ $t('pro.configPorts') }}<textarea v-model="form.ports" class="q-input font-mono" placeholder="8080:80" spellcheck="false" /></label>
        </div>
        <label>{{ $t('pro.configMounts') }}<textarea v-model="form.mounts" class="q-input font-mono" placeholder="/volume1/docker/web:/app/data" spellcheck="false" /></label>
        <label>{{ $t('pro.configEnv') }}<textarea v-model="form.env" class="q-input font-mono" placeholder="TZ=Asia/Shanghai&#10;-DEBUG" autocomplete="off" spellcheck="false" /></label>
        <div class="-mt-2 text-xs leading-relaxed text-muted">{{ $t('pro.configEnvHelp') }}<p v-if="keys" class="break-all font-mono">{{ keys }}</p></div>
      </template>
      <p v-else class="text-muted">{{ $t('pro.configLimited') }}</p>
    </section>
    <p v-if="error" role="alert" class="mt-3 text-danger">{{ error }}</p>
    <template #footer>
      <button class="q-btn" :disabled="busy" @click="review ? review=undefined : emit('close')">{{ $t(review ? 'pro.configBack' : 'window.close') }}</button>
      <button v-if="form" class="q-btn q-btn-primary" :disabled="busy" @click="review ? commit() : preview()">{{ $t(busy ? 'pro.busy' : !review ? 'pro.configPreview' : review.recreate ? 'pro.configReplace' : 'pro.configApply') }}</button>
    </template>
  </AppDialog>
</template>
