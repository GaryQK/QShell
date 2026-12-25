<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useDataStore } from "@/stores/data";
const props = defineProps<{ x: number; y: number }>();
const emit = defineEmits<{close: []}>();
const menu = ref<HTMLElement>();
const data = useDataStore();
onMounted(() => {
  const el = menu.value;
  if (!el) return;
  el.style.left = Math.max(4, Math.min(props.x, innerWidth - el.offsetWidth - 6)) + 'px';
  el.style.top = Math.max(4, Math.min(props.y, innerHeight - el.offsetHeight - 6)) + 'px';
  el.focus();
});
</script>
<template>
  <Teleport to="body">
    <div v-if="data.vault?.unlocked" class="fixed inset-0 z-40" @pointerdown.self="emit('close')" @contextmenu.prevent.self="emit('close')" @keydown.esc="emit('close')">
      <div ref="menu" role="menu" tabindex="-1" class="fixed max-h-[90vh] min-w-48 overflow-auto rounded-xl border border-line bg-raised p-1 shadow-xl outline-none" @click="emit('close')"><slot /></div>
    </div>
  </Teleport>
</template>
<style scoped>
:slotted(button) { display:block; width:100%; padding:7px 12px; text-align:left; border-radius:7px; font-size:13px; }
:slotted(button:hover), :slotted(button:focus-visible) { background:var(--color-hover); color:var(--q-accent); }
</style>
