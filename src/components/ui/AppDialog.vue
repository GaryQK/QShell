<script setup lang="ts">
import { computed } from "vue";
import { useDataStore } from "@/stores/data";
import { X } from "@lucide/vue";
import {
  DialogClose, DialogContent, DialogDescription, DialogOverlay, DialogPortal, DialogRoot, DialogTitle,
} from "reka-ui";

const open = defineModel<boolean>("open", { required: true });
const data = useDataStore();
const props = withDefaults(defineProps<{ title: string; description?: string; width?: string; allowLocked?: boolean }>(), {
  description: "",
  width: "520px",
});
// Dialog portals live outside the workspace hidden by the lock screen. Suspend
// their focus traps without discarding unsaved editor content.
const suspended = computed(() => !props.allowLocked && data.vault?.unlocked === false && open.value);
</script>

<template>
  <DialogRoot :open="open && !suspended" :unmount-on-hide="!suspended" @update:open="!suspended && (open=$event)">
    <DialogPortal>
      <DialogOverlay class="q-overlay fixed inset-0 z-40 bg-black/55 backdrop-blur-sm" />
      <DialogContent
        class="q-dialog fixed z-50 flex flex-col border border-line bg-surface shadow-2xl max-md:inset-x-0 max-md:bottom-0 max-md:max-h-[92dvh] max-md:rounded-t-3xl md:top-1/2 md:left-1/2 md:max-h-[86vh] md:-translate-1/2 md:rounded-2xl"
        :style="{ width: `min(100vw, ${width})` }"
      >
        <header class="flex items-start gap-4 px-6 pt-5 pb-4">
          <div class="min-w-0 flex-1">
            <DialogTitle class="text-base font-semibold">{{ title }}</DialogTitle>
            <DialogDescription class="mt-1 leading-relaxed text-muted" :class="{ 'sr-only': !description }">
              {{ description || title }}
            </DialogDescription>
          </div>
          <DialogClose class="-mr-2 grid size-8 place-items-center rounded-lg text-muted hover:bg-hover hover:text-text" :aria-label="$t('window.close')">
            <X :size="17" />
          </DialogClose>
        </header>
        <div class="min-h-0 flex-1 overflow-y-auto px-6 pb-6"><slot /></div>
        <footer v-if="$slots.footer" class="flex justify-end gap-2 border-t border-line px-6 py-4" style="padding-bottom: max(16px, env(safe-area-inset-bottom))">
          <slot name="footer" />
        </footer>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>

<style>
.q-overlay[data-state="open"] {
  animation: q-fade 0.18s;
}
.q-dialog[data-state="open"] {
  animation: q-rise 0.28s var(--ease-spring);
}
@keyframes q-fade {
  from {
    opacity: 0;
  }
}
@keyframes q-rise {
  from {
    opacity: 0;
    margin-top: 14px;
  }
}
</style>
