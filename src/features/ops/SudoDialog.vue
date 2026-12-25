<script setup lang="ts">
import { ref, watch } from "vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { useSudoStore } from "@/stores/sudo";
import { errorText } from "@/stores/toasts";

const sudo = useSudoStore();
const password = ref("");
const error = ref("");
const busy = ref(false);
watch(() => sudo.request, () => {
  password.value = "";
  error.value = "";
});

async function submit() {
  busy.value = true;
  try {
    await sudo.submit(password.value);
  } catch (e) {
    error.value = errorText(e);
    password.value = "";
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <AppDialog :open="!!sudo.request" :title="$t('sudo.title')" :description="$t('sudo.body')" width="420px" @update:open="sudo.finish(false)">
    <form id="sudo-form" @submit.prevent="submit">
      <Field :label="$t('sudo.password')"><input v-model="password" class="q-input" type="password" autofocus autocomplete="off" /></Field>
      <p v-if="error" class="mt-3 text-danger" role="alert">{{ error }}</p>
    </form>
    <template #footer>
      <button class="q-btn" @click="sudo.finish(false)">{{ $t("common.cancel") }}</button>
      <button class="q-btn q-btn-primary" type="submit" form="sudo-form" :disabled="!password || busy">{{ $t("common.continue") }}</button>
    </template>
  </AppDialog>
</template>
