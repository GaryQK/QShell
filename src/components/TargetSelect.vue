<script setup lang="ts">
import { computed } from "vue";
import { useDataStore } from "@/stores/data";
import { useSessionStore } from "@/stores/sessions";

const model = defineModel<string>({ required: true });
const data = useDataStore();
const sessions = useSessionStore();
const targets = computed(() => {
  const quick = new Map(sessions.items.filter((s) => s.target.startsWith("quick:")).map((s) => [s.target, s.title]));
  return [...data.hosts.map((h) => ({ id: h.id, name: h.name })), ...[...quick].map(([id, name]) => ({ id, name }))];
});
defineExpose({ nameOf: (id: string) => targets.value.find((t) => t.id === id)?.name ?? "" });
</script>

<template>
  <select v-model="model" class="q-input w-48! max-md:w-full!" :aria-label="$t('files.host')">
    <option value="" disabled>{{ $t("files.host") }}</option>
    <option v-for="item in targets" :key="item.id" :value="item.id">{{ item.name }}</option>
  </select>
</template>
