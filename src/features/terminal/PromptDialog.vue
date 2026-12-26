<script setup lang="ts">
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { ShieldAlert, ShieldQuestion } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { api, type Question } from "@/lib/api";

const queue = ref<{ id: string; question: Question }[]>([]);
const answers = ref<string[]>([]);
const current = computed(() => queue.value[0]);
const question = computed(() => current.value?.question);
const changed = computed(() => question.value?.kind === "hostKey" && question.value.previous.length > 0);
const fields = computed(() => {
  const q = question.value;
  if (q?.kind === "keyboard") return q.fields;
  return q && q.kind !== "hostKey" && q.kind !== "command" ? [{ label: "", echo: false }] : [];
});
watch(current, () => (answers.value = fields.value.map(() => "")));

function answer(value: string[] | null) {
  const item = queue.value.shift();
  if (item) void api.answerPrompt(item.id, value);
}

const stops: UnlistenFn[] = [];
onMounted(async () => {
  stops.push(
    await listen<{ id: string; question: Question }>("ssh:prompt", (e) => queue.value.push(e.payload)),
    await listen<string>("ssh:prompt-withdrawn", (e) => {
      queue.value = queue.value.filter((item) => item.id !== e.payload);
    }),
  );
});
onBeforeUnmount(() => stops.forEach((stop) => stop()));
</script>

<template>
  <AppDialog v-if="question?.kind === 'hostKey'" :key="current!.id" :open="true" :title="$t(changed ? 'prompt.keyChanged' : 'prompt.keyNew')" :description="$t(changed ? 'prompt.keyChangedBody' : 'prompt.keyNewBody')" width="500px" @update:open="answer(null)">
    <div class="q-card flex gap-3.5 p-4" :class="{ 'border-danger!': changed }">
      <component :is="changed ? ShieldAlert : ShieldQuestion" :size="22" class="shrink-0" :class="changed ? 'text-danger' : 'text-accent'" />
      <div class="min-w-0 space-y-1.5" data-selectable>
        <p class="font-medium">{{ question.address }}:{{ question.port }}</p>
        <p class="font-mono text-xs break-all">{{ question.algorithm }}<br />{{ question.fingerprint }}</p>
        <p v-if="changed" class="font-mono text-xs break-all text-muted line-through">{{ question.previous.join("\n") }}</p>
      </div>
    </div>
    <template #footer>
      <button class="q-btn" :class="{ 'q-btn-primary': changed }" @click="answer(null)">{{ $t("common.cancel") }}</button>
      <button class="q-btn" :class="changed ? 'text-danger!' : 'q-btn-primary'" @click="answer(['trust'])">{{ $t(changed ? "prompt.replaceKey" : "prompt.trust") }}</button>
    </template>
  </AppDialog>

  <AppDialog v-else-if="question?.kind === 'command'" :key="current!.id" :open="true" :title="$t('prompt.command')" :description="$t('prompt.commandBody', { host: question.host })" width="540px" @update:open="answer(null)">
    <div class="q-card flex gap-3.5 border-danger! p-4">
      <ShieldAlert :size="22" class="shrink-0 text-danger" />
      <code class="max-h-48 min-w-0 flex-1 overflow-auto font-mono text-xs leading-relaxed break-all whitespace-pre-wrap" data-selectable>{{ question.command }}</code>
    </div>
    <template #footer>
      <button class="q-btn text-danger!" @click="answer(['run'])">{{ $t("prompt.runCommand") }}</button>
      <button class="q-btn q-btn-primary" @click="answer(null)">{{ $t("common.cancel") }}</button>
    </template>
  </AppDialog>

  <AppDialog
    v-else-if="question"
    :key="current!.id"
    :open="true"
    :title="$t(`prompt.${question.kind}`, { host: question.host })"
    :description="question.kind === 'keyboard' ? question.instructions : question.kind === 'password' ? question.username : ''"
    width="420px"
    @update:open="answer(null)"
  >
    <form id="prompt-form" class="space-y-3.5" @submit.prevent="answer(answers)">
      <Field v-for="(field, index) in fields" :key="index" :label="field.label || $t(question.kind === 'passphrase' ? 'host.passphrase' : 'host.password')">
        <input v-model="answers[index]" class="q-input" :type="field.echo ? 'text' : 'password'" :autofocus="index === 0" autocomplete="off" />
      </Field>
      <p v-if="question.kind !== 'keyboard' && question.retry" class="text-danger" role="alert">{{ $t("prompt.retry") }}</p>
    </form>
    <template #footer>
      <button class="q-btn" @click="answer(null)">{{ $t("common.cancel") }}</button>
      <button class="q-btn q-btn-primary" type="submit" form="prompt-form">{{ $t("common.continue") }}</button>
    </template>
  </AppDialog>
</template>
