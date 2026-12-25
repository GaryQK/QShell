<script setup lang="ts">
defineProps<{ label: string; hint?: string }>();
</script>

<template>
  <label class="block">
    <span class="mb-1.5 block text-xs font-medium text-muted">{{ label }}</span>
    <slot />
    <span v-if="hint" class="mt-1.5 block text-[11.5px] leading-relaxed text-muted">{{ hint }}</span>
  </label>
</template>
