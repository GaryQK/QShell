<script setup lang="ts">
import { computed, ref } from "vue";
import { containerName, type Container } from "@/lib/docker";
import { MAX_LOG_SOURCES, type LogSource } from "@/lib/dockerLogs";

const props = defineProps<{ candidates: Container[] }>();
const emit = defineEmits<{ start: [sources: LogSource[]] }>();
const search = ref("");
const selected = ref<string[]>([]);
const choices = computed(() => props.candidates.map(c => ({
  id: c.Id,
  name: containerName(c),
  image: c.Image,
  service: [c.Labels?.["com.docker.compose.project"], c.Labels?.["com.docker.compose.service"]].filter(Boolean).join(" / "),
  state: c.State,
})));
const visible = computed(() => {
  const term = search.value.trim().toLowerCase();
  return choices.value.filter(c => [c.name, c.id, c.image, c.service].some(s => s.toLowerCase().includes(term)));
});
const picked = computed(() => choices.value.filter(c => selected.value.includes(c.id)));
function start() {
  if (picked.value.length && picked.value.length <= MAX_LOG_SOURCES) {
    emit("start", picked.value.map(({ id, name }) => ({ id, name })));
  }
}
</script>

<template>
  <p class="mb-3 text-xs text-muted">{{ $t('pro.logPick', { n: MAX_LOG_SOURCES }) }}</p>
  <input v-model="search" class="q-input" type="search" :placeholder="$t('pro.logSearch')" :aria-label="$t('pro.logSearch')" />
  <div class="my-3 max-h-[44vh] divide-y divide-line overflow-y-auto rounded-xl border border-line">
    <label v-for="c in visible" :key="c.id" class="flex items-center gap-3 px-4 py-3 hover:bg-hover" :class="{ 'bg-accent/10': selected.includes(c.id) }">
      <input v-model="selected" type="checkbox" :value="c.id" :aria-label="c.name" :disabled="selected.length >= MAX_LOG_SOURCES && !selected.includes(c.id)" />
      <span class="min-w-0 flex-1">
        <strong class="block truncate">{{ c.name }}</strong>
        <span class="block truncate text-xs text-muted" :title="c.image">{{ c.image }}</span>
        <span v-if="c.service" class="block truncate text-xs text-accent">{{ c.service }}</span>
      </span>
      <span class="text-right text-xs text-muted">{{ c.state }}<code class="block" :title="c.id">{{ c.id.slice(0,12) }}</code></span>
    </label>
    <p v-if="!visible.length" class="p-5 text-center text-muted">{{ $t('pro.logNoMatch') }}</p>
  </div>
  <div class="flex flex-wrap items-center gap-2">
    <button v-for="c in picked" :key="c.id" class="seg max-w-44" @click="selected = selected.filter(id => id !== c.id)"><span class="truncate">{{ c.name }}</span> ×</button>
    <span class="ml-auto text-xs tabular-nums text-muted">{{ picked.length }} / {{ MAX_LOG_SOURCES }}</span>
    <button class="q-btn q-btn-primary" :disabled="!picked.length" @click="start">{{ $t('pro.logStart') }}</button>
  </div>
</template>
