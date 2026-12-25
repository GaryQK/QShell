<script setup lang="ts">
import type { Component } from "vue";

defineProps<{ icon: Component; title: string; body: string }>();
</script>

<template>
  <div class="flex flex-col items-center px-6 py-12 text-center">
    <div class="relative mb-6 grid size-20 place-items-center">
      <div class="absolute inset-0 rotate-6 rounded-3xl border border-line bg-hover" />
      <div class="absolute inset-0 -rotate-3 rounded-3xl border border-line bg-raised" />
      <component :is="icon" :size="32" :stroke-width="1.5" class="relative text-accent" />
    </div>
    <h2 class="text-base font-semibold">{{ title }}</h2>
    <p class="mt-2 max-w-sm leading-relaxed text-muted">{{ body }}</p>
    <div v-if="$slots.default" class="mt-6"><slot /></div>
  </div>
</template>
