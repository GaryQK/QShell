<script setup lang="ts">
import { ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, type ConfigHost } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { errorText, useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

const open = defineModel<boolean>("open", { required: true });
const { t } = useI18n();
const data = useDataStore();
const ui = useUiStore();
const toasts = useToastStore();
const text = ref<string>();
const found = ref<ConfigHost[]>([]);
const skipped = ref<string[]>([]);
const selected = ref<string[]>([]);
const error = ref("");

async function preview(source?: string) {
  error.value = "";
  found.value = [];
  skipped.value = [];
  text.value = source;
  try {
    const parsed = await api.previewConfig(source);
    found.value = parsed.hosts;
    skipped.value = parsed.skipped;
    const exists = (h: ConfigHost) => data.hosts.some((x) => x.address === h.address && x.port === h.port && x.username === h.username);
    selected.value = parsed.hosts.filter((h) => !exists(h)).map((h) => h.alias);
  } catch (e) {
    error.value = errorText(e);
  }
}
watch(open, (isOpen) => {
  if (isOpen && !ui.info.mobile) void preview();
});

async function choose(event: Event) {
  const file = (event.target as HTMLInputElement).files?.[0];
  if (file) await preview(await file.text());
}

async function run() {
  try {
    const report = await api.importConfig(selected.value, text.value);
    data.edits++;
    await data.refresh();
    open.value = false;
    toasts.success(t("importer.done", { n: report.imported }));
    if (report.missingKeys.length) {
      toasts.error({ code: "", message: t("importer.missingKeys", { names: report.missingKeys.join(", ") }) });
    }
  } catch (e) {
    error.value = errorText(e);
  }
}
</script>

<template>
  <AppDialog v-model:open="open" :title="$t('importer.title')" :description="$t('importer.body')">
    <label class="q-btn w-full cursor-pointer border-dashed!">{{ $t("importer.choose") }}<input type="file" class="sr-only" @change="choose" /></label>
    <p v-if="error" class="mt-4 text-danger" role="alert">{{ error }}</p>
    <ul class="mt-4 space-y-1">
      <li v-for="host in found" :key="host.alias">
        <label class="flex cursor-pointer items-center gap-3 rounded-xl px-3 py-2 hover:bg-hover">
          <input v-model="selected" type="checkbox" :value="host.alias" class="size-4 accent-(--q-accent)" />
          <span class="min-w-0 flex-1 truncate font-medium">{{ host.alias }}</span>
          <span class="truncate font-mono text-[11.5px] text-muted">{{ host.username ? `${host.username}@` : "" }}{{ host.address }}:{{ host.port }}</span>
        </label>
      </li>
    </ul>
    <p v-if="skipped.length" class="mt-4 leading-relaxed text-warning">{{ $t("importer.skipped", { lines: skipped.join("; ") }) }}</p>
    <template #footer>
      <button class="q-btn" @click="open = false">{{ $t("common.cancel") }}</button>
      <button class="q-btn q-btn-primary" :disabled="!selected.length" @click="run">{{ $t("importer.run", { n: selected.length }) }}</button>
    </template>
  </AppDialog>
</template>
