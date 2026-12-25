<script setup lang="ts">
import { computed, ref } from "vue";
import { SlidersHorizontal } from "@lucide/vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, type TransferPolicy } from "@/lib/api";
import { useTransferStore } from "@/stores/transfers";
import { errorText } from "@/stores/toasts";

const transfers = useTransferStore();
const open = ref(false);
const draft = ref<TransferPolicy>();
const busy = ref(false);
const error = ref("");
const valid = computed(() => {
  const n = draft.value?.kib;
  return n === 0 || (typeof n === "number" && Number.isInteger(n) && n >= 64 && n <= 1048576);
});
async function load() {
  draft.value = undefined;
  error.value = "";
  open.value = busy.value = true;
  try { draft.value = await api.transferPolicy(); }
  catch (e) { error.value = errorText(e); }
  finally { busy.value = false; }
}
async function save() {
  if (!draft.value || !valid.value || busy.value || transfers.active.length) return;
  busy.value = true;
  error.value = "";
  try {
    await api.transferPolicy({ ...draft.value });
    open.value = false;
  } catch (e) { error.value = errorText(e); }
  finally { busy.value = false; }
}
</script>
<template>
  <button class="icon-btn" :disabled="busy" :aria-label="$t('pro.transferSettings')" :title="$t('pro.transferSettings')" @click="load"><SlidersHorizontal :size="16" /></button>
  <AppDialog v-model:open="open" :title="$t('pro.transferSettings')" :description="$t('pro.policyHint')">
    <div v-if="draft" class="space-y-4">
      <label class="block">{{ $t('pro.parallel') }}
        <select v-model="draft.parallel" class="q-input mt-1"><option v-for="n in 8" :key="n" :value="n">{{ n }}</option></select>
      </label>
      <label class="block">{{ $t('pro.rateLimit') }}
        <input v-model.number="draft.kib" class="q-input mt-1" type="number" min="0" max="1048576" step="1" :aria-invalid="!valid" />
        <span class="text-xs" :class="valid ? 'text-muted' : 'text-danger'">{{ $t('pro.rateHint') }}</span>
      </label>
      <label class="block">{{ $t('pro.retries') }}
        <select v-model="draft.retries" class="q-input mt-1"><option v-for="n in [0,1,2,3]" :key="n" :value="n">{{ n }}</option></select>
      </label>
      <p class="text-xs leading-relaxed text-muted">{{ $t('pro.retryHint') }}</p>
      <p v-if="transfers.active.length" class="text-warning">{{ $t('pro.queueBusy') }}</p>
    </div>
    <p v-if="error" role="alert" class="text-danger">{{ error }}</p>
    <template #footer>
      <button class="q-btn" @click="open = false">{{ $t('common.cancel') }}</button>
      <button class="q-btn q-btn-primary" :disabled="busy || !valid || !!transfers.active.length" @click="save">{{ $t('common.save') }}</button>
    </template>
  </AppDialog>
</template>
