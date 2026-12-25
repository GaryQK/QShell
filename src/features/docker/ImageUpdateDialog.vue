<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, dockerFor } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { containerName, type Container, type Image } from "@/lib/docker";
import { replaceSimple, simpleContainer, type Inspection } from "@/lib/containerPlan";
import { compareRegistry, imageTag, localTag, pullImage, repositoryDigests } from "@/lib/imageUpdates";
import { useUiStore } from "@/stores/ui";
import { useSudoStore } from "@/stores/sudo";
import { errorText, useToastStore } from "@/stores/toasts";

const props = defineProps<{ target: string; host: string; source: Container; images: Image[] }>();
const emit = defineEmits<{ close: []; refresh: [] }>();
const { t } = useI18n();
const ui = useUiStore(), sudo = useSudoStore(), toast = useToastStore();
const { target, source } = props;
const call = dockerFor(target, useDataStore().hosts);
type Action = "inspect" | "query" | "pull" | "rebuild";
const busy = ref<Action>();
const failure = ref("");
const snapshot = ref<{ original: string; tag: string; simple: boolean }>();
const tag = computed(() => imageTag(snapshot.value?.tag ?? ""));
const local = computed(() => tag.value && localTag(props.images, tag.value));
// A pull can move the tag away from the image the container still uses.
// Compare each independently; never substitute the new tag for the old ID.
const comparisons = computed(() => {
  const original = props.images.find(i => i.Id === snapshot.value?.original);
  const rows = [{ label: "pro.containerDigest", digests: repositoryDigests(original, tag.value?.repository ?? "") }];
  if (local.value && local.value.id !== snapshot.value?.original) {
    rows.push({ label: "pro.localImage", digests: local.value.digests });
  }
  return rows;
});
const remote = ref<string>();
const confirm = ref<"pull" | "rebuild">();
const progress = ref("");
const changed = computed(() => !!local.value && local.value.id !== snapshot.value?.original);
const writing = computed(() => busy.value === "pull" || busy.value === "rebuild");
let active = true, epoch = 0;
function invalidate() {
  epoch++;
  remote.value = confirm.value = undefined;
  failure.value = "";
}
watch(() => JSON.stringify([local.value?.id, comparisons.value]), invalidate, { flush: "sync" });
onBeforeUnmount(() => { active = false; invalidate(); });

async function run(action: Action) {
  if (busy.value || !active) return;
  const generation = epoch;
  busy.value = action;
  failure.value = progress.value = "";
  confirm.value = undefined;
  const mutation = writing.value;
  if (mutation) ui.jobs++;
  try {
    if (action === "inspect") {
      // Engine summaries can replace the original tag with an ID after a pull.
      const info = await api.docker<Inspection>(target, "GET", "/containers/" + source.Id + "/json");
      if (info.Id !== source.Id) throw Error(t("pro.inspectState"));
      if (active) snapshot.value = { original: info.Image, tag: info.Config.Image, simple: simpleContainer(info) };
      return;
    }
    const reference = tag.value?.reference;
    if (!reference || !snapshot.value) return;
    if (action === "query") {
      remote.value = undefined;
      const result = await sudo.run(target, async () => {
        if (active && generation === epoch) return api.docker<string | null>(target, "GET", "/distribution/" + reference + "/json");
      });
      if (active && generation === epoch && result !== undefined) remote.value = result ?? "";
    } else if (action === "pull") {
      remote.value = undefined;
      await pullImage(target, reference, text => { progress.value = text; });
      if (active) toast.success(t("docker.pulled", { name: reference }));
    } else if (snapshot.value.simple && changed.value && local.value) {
      const backup = await replaceSimple(target, source.Id, snapshot.value.original, snapshot.value.tag, local.value.id, call, () => active && generation === epoch);
      toast.success(t("pro.backupName") + " · " + backup);
      emit("close");
    }
  } catch (e) {
    if (active && (mutation || epoch === generation)) failure.value = action === "query" ? t("pro.registryFailed") : errorText(e);
  } finally {
    busy.value = undefined;
    if (mutation) { ui.jobs--; if (active) emit("refresh"); }
  }
}
onMounted(() => run("inspect"));
</script>

<template>
  <AppDialog :open="true" width="620px" :title="$t('pro.checkImage') + ' · ' + host" :description="$t('pro.checkHelp')" @update:open="!writing && emit('close')">
    <div v-if="snapshot" class="space-y-3 break-all" data-selectable>
      <p class="font-semibold">{{ containerName(source) }} · {{ tag?.reference ?? snapshot.tag }}</p>
      <div class="space-y-1 rounded-lg bg-hover p-3 text-xs">
        <p class="text-muted">{{ $t('pro.containerImage') }}</p><code>{{ snapshot.original }}</code>
        <template v-if="local">
          <p class="mt-2 text-muted">{{ $t('pro.localImage') }}</p><code>{{ local.id }}</code>
          <p :class="changed ? 'text-warning' : 'text-success'">{{ $t(changed ? 'pro.imageChanged' : 'pro.sameImage') }}</p>
        </template>
        <p v-else class="text-warning">{{ $t(tag ? 'pro.noLocalTag' : 'pro.immutableImage') }}</p>
      </div>
      <template v-if="tag">
        <div v-if="remote !== undefined" class="space-y-1 text-xs">
          <div v-for="row in comparisons" :key="row.label" class="space-y-1 py-1">
            <p class="font-semibold text-accent">{{ $t(row.label) }} · {{ $t('pro.' + compareRegistry(row.digests, remote)) }}</p>
            <code v-for="hash in row.digests" :key="hash" class="block">{{ hash }}</code>
          </div>
          <p v-if="remote">{{ $t('pro.registryDigest') }} · <code>{{ remote }}</code></p>
        </div>
        <p v-if="source.Labels?.['com.docker.compose.project']" class="text-muted">{{ $t('pro.composeUpdate') }}</p>
        <p v-if="confirm" class="text-warning">{{ $t(confirm === 'pull' ? 'pro.pullHint' : 'pro.rebuildHint') }}</p>
        <div v-else class="flex flex-wrap gap-2">
          <button class="q-btn q-btn-primary" :disabled="!!busy" @click="run('query')">{{ $t('pro.registryCheck') }}</button>
          <button class="q-btn" :disabled="!!busy" @click="confirm = 'pull'">{{ $t('docker.pull') }}</button>
          <button v-if="snapshot.simple && changed" class="q-btn" :disabled="!!busy" @click="confirm = 'rebuild'">{{ $t('pro.rebuild') }}</button>
        </div>
      </template>
    </div>
    <p v-if="busy" class="mt-3 break-all text-accent">{{ progress || $t('pro.busy') }}</p>
    <p v-if="failure" class="mt-3 break-all text-danger">{{ failure }}</p>
    <template #footer>
      <button v-if="confirm" class="q-btn" @click="confirm = undefined">{{ $t('common.cancel') }}</button>
      <button v-else class="q-btn" :disabled="writing" @click="emit('close')">{{ $t('window.close') }}</button>
      <button v-if="confirm" class="q-btn text-warning!" @click="run(confirm)">{{ $t(confirm === 'pull' ? 'pro.confirmPull' : 'pro.rebuild') }}</button>
    </template>
  </AppDialog>
</template>
