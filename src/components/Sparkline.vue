<script setup lang="ts">
import { computed } from "vue";

const props = defineProps<{ values: number[]; second?: number[]; max?: number }>();
const WIDTH = 240;
const HEIGHT = 48;
const POINTS = 60;

const top = computed(() => props.max ?? Math.max(1, ...props.values, ...(props.second ?? [])) * 1.1);

function line(values: number[]) {
  const count = Math.min(POINTS, Math.max(8, values.length));
  const step = WIDTH / (count - 1);
  const offset = count - values.length;
  return values.map((v, i) => `${((offset + i) * step).toFixed(1)},${(HEIGHT - 1 - (v / top.value) * (HEIGHT - 3)).toFixed(1)}`);
}
const area = computed(() => {
  const points = line(props.values);
  if (points.length < 2) return "";
  return `M${points[0]!.split(",")[0]},${HEIGHT} L${points.join(" L")} L${WIDTH},${HEIGHT} Z`;
});
</script>

<template>
  <svg :viewBox="`0 0 ${WIDTH} ${HEIGHT}`" preserveAspectRatio="none" class="h-12 w-full" aria-hidden="true">
    <path :d="area" fill="currentColor" opacity="0.13" />
    <polyline :points="line(values).join(' ')" fill="none" stroke="currentColor" stroke-width="1.6" vector-effect="non-scaling-stroke" stroke-linejoin="round" />
    <polyline v-if="second" :points="line(second).join(' ')" fill="none" stroke="var(--q-accent-alt)" stroke-width="1.6" vector-effect="non-scaling-stroke" stroke-linejoin="round" />
  </svg>
</template>
