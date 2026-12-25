<script setup lang="ts">
import { LockKeyhole, ShieldCheck } from "@lucide/vue";
import { computed, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { api } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { errorText, useToastStore } from "@/stores/toasts";

const open = defineModel<boolean>("open", { required: true });
const { t } = useI18n();
const data = useDataStore();
const toasts = useToastStore();
const form = reactive({ current: "", password: "", confirm: "" });
const busy = ref(false);
const error = ref("");
const protectedByPassword = computed(() => data.vault?.mode === "password");
const mismatch = computed(() => form.confirm !== "" && form.confirm !== form.password);
const canSet = computed(
  () => form.password.length >= 8 && form.confirm === form.password && (!protectedByPassword.value || form.current !== ""),
);

function reset() {
  Object.assign(form, { current: "", password: "", confirm: "" });
  error.value = "";
}
watch(open, reset);

async function run(action: () => ReturnType<typeof api.vaultLock>, message: string) {
  busy.value = true;
  error.value = "";
  try {
    await data.applyVault(await action());
    reset();
    if (message) toasts.success(message);
    else open.value = false;
  } catch (e) {
    error.value = errorText(e);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <AppDialog v-model:open="open" :title="$t('vault.title')" width="460px">
    <div class="q-card flex items-start gap-3 p-4">
      <ShieldCheck :size="20" class="mt-0.5 shrink-0 text-success" />
      <div>
        <p class="font-medium">{{ $t(protectedByPassword ? "vault.modePassword" : "vault.modeKeychain") }}</p>
        <p class="mt-1 leading-relaxed text-muted">{{ $t("vault.about") }}</p>
      </div>
    </div>
    <form class="mt-5 space-y-3.5" @submit.prevent="run(() => api.vaultSetPassword(form.password, form.current || undefined), t('vault.saved'))">
      <Field v-if="protectedByPassword" :label="$t('vault.current')"><input v-model="form.current" class="q-input" type="password" /></Field>
      <Field :label="$t('vault.newPassword')" :hint="$t('vault.forgetWarning')"><input v-model="form.password" class="q-input" type="password" /></Field>
      <Field :label="$t('vault.confirm')" :hint="mismatch ? $t('vault.mismatch') : ''"><input v-model="form.confirm" class="q-input" type="password" /></Field>
      <p v-if="error" class="text-danger" role="alert">{{ error }}</p>
      <button class="q-btn q-btn-primary w-full" :disabled="!canSet || busy">{{ $t(protectedByPassword ? "vault.change" : "vault.enable") }}</button>
    </form>
    <div v-if="protectedByPassword" class="mt-2.5 flex gap-2.5">
      <button class="q-btn flex-1" :disabled="busy" @click="run(api.vaultLock, '')"><LockKeyhole :size="15" />{{ $t("vault.lockNow") }}</button>
      <button class="q-btn flex-1" :disabled="!form.current || busy" @click="run(() => api.vaultRemovePassword(form.current), t('vault.removed'))">{{ $t("vault.remove") }}</button>
    </div>
  </AppDialog>
</template>
