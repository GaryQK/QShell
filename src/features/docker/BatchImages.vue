<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, watch } from "vue";
import { Search, ShieldCheck } from "@lucide/vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import type { Container, Image } from "@/lib/docker";
import { batchLimit, digestResults, needsOriginal, runQueue, tagGroups, type Original, type TagGroup, type CheckResult } from "@/lib/dockerBatch";
import { useDockerReports } from "./useDockerReports";

const props = defineProps<{ target: string; host: string; containers: Container[]; images: Image[] }>();
const emit = defineEmits<{ close: [] }>();
const reports = useDockerReports(props.target);
const step = ref<"reading" | "choose" | "review" | "running" | "done" | "stale">("reading");
const inventory = shallowRef<{ groups: TagGroup[]; skipped: string[] }>({ groups: [], skipped: [] });
const selected = ref<string[]>([]);
const search = ref("");
const results = ref(new Map<string, CheckResult[] | "failed">());
const reading = ref(0);
const pending = ref(0);
const canceled = ref(false);
const problemsOnly = ref(false);
const choosing = computed(() => step.value === "choose");
const chosen = computed(() => inventory.value.groups.filter(g => selected.value.includes(g.reference)));
const visible = computed(() => {
  if (!choosing.value) return chosen.value.filter(g => {
    const result = results.value.get(g.reference);
    return !problemsOnly.value || !Array.isArray(result) || result.some(r => r !== "digestMatches") || g.containers.some(c => c.drift);
  });
  const q = search.value.toLowerCase().trim();
  return inventory.value.groups.filter(g => [g.reference, ...g.containers.map(c => c.name)].some(name => name.toLowerCase().includes(q)));
});
const summary = computed(() => {
  const counts = { digestDiffers: 0, digestMatches: 0, digestUnknown: 0, failed: 0 };
  for (const g of chosen.value) {
    const result = results.value.get(g.reference);
    if (result === "failed") counts.failed += g.containers.length;
    else if (result) for (const status of result) counts[status]++;
  }
  return counts;
});
const colors = { digestDiffers: "text-warning", digestMatches: "text-success", digestUnknown: "text-muted", failed: "text-danger", pending: "text-muted" };
function status(key: string, index: number) {
  const result = results.value.get(key);
  return result === "failed" ? "failed" : result?.[index] ?? "pending";
}

// Ignore uptime and ordering changes, but never reuse a review for a different
// set of containers, local tags or manifest digests.
watch(() => JSON.stringify([
  props.containers.map(c => JSON.stringify([c.Id,c.Image,c.ImageID,c.Names])).sort(),
  props.images.map(i => JSON.stringify([i.Id,i.RepoTags,i.RepoDigests])).sort(),
]), () => {
  reports.cancel();
  step.value = "stale";
  results.value.clear();
});
async function prepare() {
  const epoch = reports.generation;
  const current = () => epoch === reports.generation;
  step.value = "reading";
  problemsOnly.value = canceled.value = false;
  selected.value = [];
  search.value = "";
  const originals = new Map<string, Original>();
  const missing = props.containers.filter(needsOriginal);
  pending.value = missing.length;
  reading.value = 0;
  await runQueue(missing, current, async c => {
    try {
      const meta = await reports.read({ kind: "original", container: c.Id });
      if (current()) originals.set(c.Id, meta);
    } catch { /* Missing or inaccessible references are skipped, never guessed. */ }
    if (current()) reading.value++;
  });
  if (!current()) return;
  inventory.value = tagGroups(props.containers, props.images, originals);
  step.value = "choose";
}
onMounted(prepare);
function choose() {
  results.value.clear();
  problemsOnly.value = canceled.value = false;
  step.value = "choose";
}
// Retrying is another review, not permission to contact registries automatically.
function retryIncomplete() {
  selected.value = chosen.value.filter(g => !Array.isArray(results.value.get(g.reference))).map(g => g.reference);
  choose();
  step.value = "review";
}
function stop() {
  reports.cancel();
  canceled.value = true;
  step.value = "done";
}
async function check() {
  if (step.value !== "review" || !chosen.value.length || chosen.value.length > batchLimit) return;
  step.value = "running";
  const epoch = reports.generation;
  const current = () => epoch === reports.generation;
  await runQueue(chosen.value, current, async group => {
    try {
      const digest = await reports.read({ kind: "digest", reference: group.reference });
      if (current()) results.value.set(group.reference, digestResults(group, digest));
    } catch {
      if (current()) results.value.set(group.reference, "failed");
    }
  });
  if (current()) step.value = "done";
}
</script>

<template>
  <AppDialog :open="true" width="840px" :title="$t('pro.batchImages') + ' · ' + host" :description="$t('pro.batchImagesHint')" @update:open="emit('close')">
    <p v-if="step === 'reading'" class="text-accent">{{ $t('pro.readingImages') }} {{ reading }}/{{ pending }}</p>
    <p v-else-if="step === 'stale'" class="text-warning">{{ $t('pro.inventoryChanged') }}</p>
    <div v-else class="space-y-3">
      <template v-if="choosing">
        <div class="flex flex-wrap items-center gap-2">
          <label class="relative min-w-40 flex-1"><Search class="absolute left-3 top-3 text-muted" :size="14" /><input v-model="search" class="q-input pl-9!" type="search" :placeholder="$t('ops.filter')" :aria-label="$t('ops.filter')" /></label>
          <button class="q-btn" :disabled="!visible.length || visible.length > batchLimit" @click="selected = visible.map(g => g.reference)">{{ $t('pro.selectVisible') }}</button>
          <button class="q-btn" :disabled="!selected.length" @click="selected = []">{{ $t('pro.clearTags') }}</button>
        </div>
        <details v-if="inventory.skipped.length" class="text-xs text-muted"><summary>{{ $t('pro.skippedImages', {count: inventory.skipped.length}) }}</summary><p class="mt-2 break-all">{{ inventory.skipped.join(', ') }}</p></details>
      </template>
      <p v-else-if="step === 'review'" class="rounded-lg bg-warning/10 p-3 text-warning">{{ $t('pro.reviewImages', {count: chosen.length}) }}</p>
      <template v-else>
        <div class="flex flex-wrap items-center gap-3 text-xs tabular-nums">
          <span v-for="(count, key) in summary" :key="key" :class="colors[key]">{{ $t('pro.batch_' + key) }} · {{ count }}</span>
          <label v-if="step === 'done'" class="ml-auto"><input v-model="problemsOnly" type="checkbox" /> {{ $t('pro.imageExceptions') }}</label>
        </div>
        <p class="text-xs text-muted">{{ $t('pro.batchDigestNote') }}</p>
        <p v-if="summary.failed" class="text-xs text-warning">{{ $t('pro.registryFailed') }}</p>
      </template>
      <div v-if="!visible.length" class="py-8 text-center text-muted">{{ $t('pro.noImageMatches') }}</div>
      <article v-for="group in visible" :key="group.reference" class="q-card space-y-2 p-3">
        <label class="flex items-start gap-2 font-mono text-xs font-semibold break-all">
          <input v-if="choosing" v-model="selected" type="checkbox" :value="group.reference" :disabled="selected.length >= batchLimit && !selected.includes(group.reference)" />
          {{ group.reference }}
        </label>
        <div v-for="(c, i) in group.containers" :key="i" class="flex flex-wrap items-center gap-2 text-xs">
          <span class="break-all text-muted">{{ c.name }}</span><span v-if="c.drift" class="text-warning">{{ $t('pro.imageChanged') }}</span>
          <span v-if="step === 'running' || step === 'done'" class="ml-auto" :class="colors[status(group.reference,i)]">{{ $t('pro.batch_' + status(group.reference,i)) }}</span>
        </div>
      </article>
    </div>
    <template #footer>
      <div class="flex w-full flex-wrap items-center justify-end gap-2">
        <span v-if="choosing" class="mr-auto text-xs text-muted">{{ $t('pro.tagsSelected', { count: selected.length, max: batchLimit }) }}</span>
        <span v-if="step === 'running' || step === 'done'" class="mr-auto text-xs text-muted">{{ $t(canceled ? 'pro.batchStopped' : 'pro.tagsChecked') }} {{ results.size }}/{{ chosen.length }}</span>
        <button v-if="step === 'running'" class="q-btn" @click="stop">{{ $t('common.cancel') }}</button>
        <button v-else class="q-btn" @click="emit('close')">{{ $t('window.close') }}</button>
        <button v-if="step === 'review' || step === 'done'" class="q-btn" @click="choose">{{ $t('pro.chooseAgain') }}</button>
        <button v-if="step === 'done' && (summary.failed || canceled)" class="q-btn" @click="retryIncomplete">{{ $t('pro.retryImageChecks') }}</button>
        <button v-if="step === 'stale'" class="q-btn" @click="prepare">{{ $t('files.refresh') }}</button>
        <button v-if="choosing" class="q-btn q-btn-primary" :disabled="!chosen.length" @click="step = 'review'">{{ $t('pro.reviewTags') }}</button>
        <button v-if="step === 'review'" class="q-btn q-btn-primary" @click="check"><ShieldCheck :size="15" />{{ $t('pro.registryCheck') }}</button>
      </div>
    </template>
  </AppDialog>
</template>
