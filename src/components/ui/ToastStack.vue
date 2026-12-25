<script setup lang="ts">
import { CircleAlert, CircleCheck, X } from "@lucide/vue";
import { useToastStore } from "@/stores/toasts";

const toasts = useToastStore();
</script>

<template>
  <TransitionGroup
    tag="div"
    name="toast"
    role="status"
    class="pointer-events-none fixed inset-x-4 bottom-20 z-[60] flex flex-col items-end gap-2 md:right-5 md:bottom-10 md:left-auto"
  >
    <div
      v-for="toast in toasts.items"
      :key="toast.id"
      class="pointer-events-auto flex w-full max-w-sm items-start gap-3 rounded-xl border border-line bg-raised px-4 py-3 shadow-2xl"
    >
      <component :is="toast.kind === 'error' ? CircleAlert : CircleCheck" :size="17" class="mt-px shrink-0" :class="toast.kind === 'error' ? 'text-danger' : 'text-success'" />
      <p class="min-w-0 flex-1 leading-relaxed break-words" data-selectable>{{ toast.text }}</p>
      <button class="text-muted hover:text-text" :aria-label="$t('window.close')" @click="toasts.dismiss(toast.id)"><X :size="15" /></button>
    </div>
  </TransitionGroup>
</template>

<style scoped>
.toast-enter-active,
.toast-leave-active {
  transition: all 0.25s var(--ease-spring);
}
.toast-enter-from,
.toast-leave-to {
  opacity: 0;
  transform: translateY(10px);
}
</style>
