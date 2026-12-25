<script setup lang="ts">
import { LockKeyhole, RotateCw } from "@lucide/vue";
import { computed, ref } from "vue";
import logo from "@/assets/logo.svg";
import { api } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { errorText } from "@/stores/toasts";

const data = useDataStore();
const password = ref("");
const confirm = ref("");
const busy = ref(false);
const error = ref("");
const setup = computed(() => data.vault?.mode === "setupRequired");
const ready = computed(() =>
  setup.value ? password.value.length >= 8 && password.value === confirm.value : password.value.length > 0,
);

async function submit() {
  if (!ready.value || busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    const run = setup.value ? api.vaultSetPassword(password.value) : api.vaultUnlock(password.value);
    await data.applyVault(await run);
  } catch (e) {
    error.value = errorText(e);
  } finally {
    password.value = "";
    confirm.value = "";
    busy.value = false;
  }
}
</script>

<template>
  <div class="grid h-full place-items-center p-6">
    <div v-if="data.vaultError" class="max-w-sm text-center">
      <img :src="logo" alt="" class="mx-auto size-16" />
      <p class="mt-5 leading-relaxed" data-selectable>{{ data.vaultError }}</p>
      <button class="q-btn mt-5" @click="data.start()"><RotateCw :size="15" />{{ $t("common.retry") }}</button>
    </div>
    <form v-else-if="data.vault" class="w-full max-w-xs text-center" @submit.prevent="submit">
      <img :src="logo" alt="" class="mx-auto size-16" />
      <h1 class="mt-5 text-lg font-semibold">{{ $t(setup ? "vault.setupTitle" : "vault.unlockTitle") }}</h1>
      <p class="mt-2 leading-relaxed text-muted">{{ $t(setup ? "vault.setupBody" : "vault.unlockBody") }}</p>
      <input v-model="password" class="q-input mt-6" type="password" autofocus :placeholder="$t('vault.password')" :aria-label="$t('vault.password')" />
      <input v-if="setup" v-model="confirm" class="q-input mt-2.5" type="password" :placeholder="$t('vault.confirm')" :aria-label="$t('vault.confirm')" />
      <p v-if="error" class="mt-3 text-danger" role="alert">{{ error }}</p>
      <button class="q-btn q-btn-primary mt-4 w-full" :disabled="!ready || busy">
        <LockKeyhole :size="15" />{{ $t(setup ? "vault.create" : "vault.unlock") }}
      </button>
    </form>
  </div>
</template>
