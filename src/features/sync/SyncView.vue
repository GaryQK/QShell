<script setup lang="ts">
import { save as pickSave, open as pickOpen } from "@tauri-apps/plugin-dialog";
import { CloudCog, Container, FileDown, FileUp, FolderSync, Globe, LoaderCircle, LockKeyhole, PlugZap, QrCode, RefreshCw } from "@lucide/vue";
import qrcode from "qrcode-generator";
import { computed, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import TargetSelect from "@/components/TargetSelect.vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { api, type SyncBackend } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useSettingsStore } from "@/stores/settings";
import { useSudoStore } from "@/stores/sudo";
import { useSyncStore } from "@/stores/sync";
import { useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

type Tab = "webdav" | "folder" | "deploy";
const { t, locale } = useI18n();
const ui = useUiStore();
const data = useDataStore();
const settings = useSettingsStore();
const sudo = useSudoStore();
const sync = useSyncStore();
const toasts = useToastStore();

const tab = ref<Tab>("webdav");
const form = reactive({ url: "", username: "", password: "", allowInvalidCerts: false, path: "", passphrase: "", auto: true, settings: true });
const busy = ref("");
const deploy = reactive({ target: "", port: 18765 });
const fileMode = ref<"export" | "import" | null>(null);
const filePass = ref("");
const fileText = ref("");
const pairing = ref<{ code: string; image: string } | null>(null);
const pairWarning = ref(false);
const pairInput = ref("");
const enabled = computed(() => !!sync.status && sync.status.backend.kind !== "off");
const insecure = computed(() => /^http:\/\//i.test(form.url.trim()));
const lastSync = computed(() =>
  sync.status?.lastSync ? new Intl.DateTimeFormat(locale.value, { dateStyle: "medium", timeStyle: "short" }).format(sync.status.lastSync) : t("sync.never"),
);

watch(() => sync.status, (status) => {
  if (!status) return;
  form.auto = status.auto;
  form.settings = status.settings;
  if (status.backend.kind === "webdav") Object.assign(form, status.backend, { password: "" });
  if (status.backend.kind === "folder") {
    form.path = status.backend.path;
    tab.value = "folder";
  }
}, { immediate: true });

function backend(): SyncBackend {
  if (tab.value === "folder") return { kind: "folder", path: form.path };
  return { kind: "webdav", url: form.url.trim(), username: form.username, password: form.password, allowInvalidCerts: form.allowInvalidCerts };
}
const input = (value: SyncBackend) => ({ backend: value, passphrase: form.passphrase || undefined, auto: form.auto, settings: form.settings });

async function guard(name: string, action: () => Promise<unknown>) {
  busy.value = name;
  try {
    await action();
  } catch (e) {
    toasts.error(e);
  } finally {
    busy.value = "";
  }
}

const test = () => guard("test", async () => {
  await api.syncTest(input(backend()));
  toasts.success(t("sync.testOk"));
});
const enable = () => guard("enable", async () => {
  // Test first, so that a wrong passphrase is caught before it is stored.
  await api.syncTest(input(backend()));
  await api.syncConfigure(input(backend()));
  form.passphrase = "";
  form.password = "";
  await sync.refresh();
  await sync.run();
});
const disable = () => guard("disable", async () => {
  await api.syncConfigure(input({ kind: "off" }));
  await sync.refresh();
});
/** Changes a switch without touching the rest of the stored setup. */
const saveFlags = () => enabled.value && guard("flags", async () => {
  const current = sync.status!.backend;
  await api.syncConfigure({ backend: current, auto: form.auto, settings: form.settings });
  await sync.refresh();
});

async function chooseFolder() {
  const path = await pickOpen({ directory: true });
  if (path) form.path = path;
}

const runDeploy = () => guard("deploy", async () => {
  const result = await sudo.run(deploy.target, () => api.syncDeploy(deploy.target, deploy.port));
  if (!result) return;
  Object.assign(form, result, { allowInvalidCerts: false });
  tab.value = "webdav";
  toasts.success(t("sync.deployed"));
});

async function chooseImport(event: Event) {
  const element = event.target as HTMLInputElement;
  const file = element.files?.[0];
  element.value = "";
  if (!file) return;
  fileText.value = await file.text();
  filePass.value = "";
  fileMode.value = "import";
}
const runFile = () => guard("file", async () => {
  if (fileMode.value === "export") {
    const text = await api.syncExport(filePass.value);
    const path = await pickSave({ defaultPath: "qshell-sync.json", filters: [{ name: "JSON", extensions: ["json"] }] });
    if (!path) return;
    await api.saveTextFile(path, text);
    toasts.success(t("sync.exported"));
  } else {
    const n = await api.syncImport(fileText.value, filePass.value);
    await data.refresh();
    await settings.load();
    toasts.success(t("sync.imported", { n }));
  }
  fileMode.value = null;
});

const showPairing = () => guard("pair", async () => {
  pairWarning.value = false;
  const code = await api.syncPairingCode();
  const qr = qrcode(0, "M");
  // The library reads one byte per character, so encode as UTF-8 first.
  qr.addData(String.fromCharCode(...new TextEncoder().encode(code)), "Byte");
  qr.make();
  pairing.value = { code, image: qr.createDataURL(6, 12) };
});
const scan = () => guard("pair", async () => {
  const { scan: read, Format, requestPermissions } = await import("@tauri-apps/plugin-barcode-scanner");
  if ((await requestPermissions()) !== "granted") return;
  pairInput.value = (await read({ formats: [Format.QRCode] })).content;
  if (pairInput.value) await finishPairing();
});
async function finishPairing() {
  await api.syncPair(pairInput.value);
  pairInput.value = "";
  await sync.refresh();
  await sync.run();
  if (!sync.error) toasts.success(t("sync.paired"));
}
const pair = () => guard("pair", finishPairing);
</script>

<template>
  <div class="h-full overflow-y-auto p-4 md:p-8">
    <div class="mx-auto max-w-3xl space-y-4">
      <section class="q-card flex flex-wrap items-center gap-4 p-5 md:p-6">
        <span class="grid size-12 shrink-0 place-items-center rounded-2xl bg-accent/12 text-accent"><CloudCog :size="24" :stroke-width="1.7" /></span>
        <div class="min-w-52 flex-1">
          <h1 class="text-lg font-semibold">{{ $t("empty.sync.title") }}</h1>
          <p class="mt-1 leading-relaxed text-muted">{{ $t("empty.sync.body") }}</p>
          <p class="mt-2 text-xs" :class="sync.error ? 'text-danger' : 'text-muted'" role="status" data-selectable>{{ sync.error || (enabled ? $t("sync.last", { time: lastSync }) : $t("sync.off")) }}</p>
        </div>
        <button v-if="enabled" class="q-btn q-btn-primary" :disabled="sync.running" @click="sync.run()"><RefreshCw :size="15" :class="{ 'animate-spin': sync.running }" />{{ $t("sync.now") }}</button>
      </section>

      <section class="q-card p-5 md:p-6">
        <h2 class="flex items-center gap-2 font-semibold"><LockKeyhole :size="16" class="text-accent" />{{ $t("sync.passphrase") }}</h2>
        <input v-model="form.passphrase" class="q-input mt-3" type="password" autocomplete="new-password" :aria-label="$t('sync.passphrase')" :placeholder="$t(sync.status?.hasPassphrase ? 'host.keepSecret' : 'sync.passphraseHint')" />
        <p class="mt-2 text-xs leading-relaxed text-muted">{{ $t("sync.passphraseBody") }}</p>
        <div class="mt-4 flex flex-wrap gap-x-8 gap-y-3">
          <label class="flex items-center gap-3"><button type="button" class="switch" role="switch" :aria-checked="form.auto" :aria-label="$t('sync.auto')" @click="form.auto = !form.auto; saveFlags()" />{{ $t("sync.auto") }}</label>
          <label class="flex items-center gap-3"><button type="button" class="switch" role="switch" :aria-checked="form.settings" :aria-label="$t('sync.settings')" @click="form.settings = !form.settings; saveFlags()" />{{ $t("sync.settings") }}</label>
        </div>
      </section>

      <section class="q-card p-5 md:p-6">
        <div class="-ml-1 flex flex-wrap gap-1" role="tablist">
          <button class="seg" role="tab" :aria-selected="tab === 'webdav'" @click="tab = 'webdav'"><Globe :size="15" />WebDAV</button>
          <button v-if="!ui.info.mobile" class="seg" role="tab" :aria-selected="tab === 'folder'" @click="tab = 'folder'"><FolderSync :size="15" />{{ $t("sync.folder") }}</button>
          <button class="seg" role="tab" :aria-selected="tab === 'deploy'" @click="tab = 'deploy'"><Container :size="15" />{{ $t("sync.deploy") }}</button>
        </div>
        <form v-if="tab === 'webdav'" class="mt-4 grid gap-4 sm:grid-cols-2" @submit.prevent="enable">
          <Field :label="$t('sync.url')" class="sm:col-span-2"><input v-model="form.url" class="q-input font-mono" type="url" required placeholder="https://dav.example.com/qshell/" spellcheck="false" autocapitalize="off" /></Field>
          <Field :label="$t('host.username')"><input v-model="form.username" class="q-input" autocomplete="off" autocapitalize="off" /></Field>
          <Field :label="$t('sync.password')"><input v-model="form.password" class="q-input" type="password" autocomplete="new-password" :placeholder="sync.status?.backend.kind === 'webdav' ? $t('host.keepSecret') : ''" /></Field>
          <p v-if="insecure" class="text-xs leading-relaxed text-warning sm:col-span-2">{{ $t("sync.httpWarning") }}</p>
          <label v-else class="flex items-center gap-2.5 text-muted sm:col-span-2"><input v-model="form.allowInvalidCerts" type="checkbox" class="size-4 accent-(--q-accent)" />{{ $t("sync.selfSigned") }}</label>
          <div class="flex flex-wrap justify-end gap-2 sm:col-span-2">
            <button v-if="enabled" type="button" class="q-btn mr-auto text-danger!" :disabled="!!busy" @click="disable">{{ $t("sync.disable") }}</button>
            <button type="button" class="q-btn" :disabled="!!busy || !form.url" @click="test"><PlugZap :size="15" />{{ $t("sync.test") }}</button>
            <button class="q-btn q-btn-primary" :disabled="!!busy || !(form.passphrase || sync.status?.hasPassphrase)"><LoaderCircle v-if="busy === 'enable'" :size="15" class="animate-spin" />{{ $t("sync.enable") }}</button>
          </div>
        </form>
        <form v-else-if="tab === 'folder'" class="mt-4 space-y-4" @submit.prevent="enable">
          <Field :label="$t('sync.folder')" :hint="$t('sync.folderHint')"><div class="flex gap-2"><input v-model="form.path" class="q-input font-mono" required spellcheck="false" /><button type="button" class="q-btn h-[38px]!" @click="chooseFolder">{{ $t("sync.choose") }}</button></div></Field>
          <div class="flex justify-end gap-2">
            <button v-if="enabled" type="button" class="q-btn mr-auto text-danger!" :disabled="!!busy" @click="disable">{{ $t("sync.disable") }}</button>
            <button class="q-btn q-btn-primary" :disabled="!!busy || !(form.passphrase || sync.status?.hasPassphrase)">{{ $t("sync.enable") }}</button>
          </div>
        </form>
        <form v-else class="mt-4 space-y-4" @submit.prevent="runDeploy">
          <p class="leading-relaxed text-muted">{{ $t("sync.deployBody") }}</p>
          <div class="flex flex-wrap items-end gap-3">
            <Field :label="$t('files.host')"><TargetSelect v-model="deploy.target" /></Field>
            <Field :label="$t('host.port')"><input v-model.number="deploy.port" class="q-input w-28! font-mono" type="number" min="1" max="65535" required /></Field>
            <button class="q-btn q-btn-primary h-[38px]!" :disabled="!!busy || !deploy.target"><LoaderCircle v-if="busy === 'deploy'" :size="15" class="animate-spin" />{{ $t("sync.deployRun") }}</button>
          </div>
        </form>
      </section>

      <div class="grid gap-4 md:grid-cols-2">
        <section class="q-card flex flex-col p-5">
          <h2 class="font-semibold">{{ $t("sync.fileTitle") }}</h2>
          <p class="mt-1.5 mb-4 flex-1 leading-relaxed text-muted">{{ $t("sync.fileBody") }}</p>
          <div class="flex gap-2">
            <button v-if="!ui.info.mobile" class="q-btn flex-1" @click="filePass = ''; fileMode = 'export'"><FileUp :size="15" />{{ $t("sync.export") }}</button>
            <label class="q-btn flex-1 cursor-pointer"><FileDown :size="15" />{{ $t("importer.short") }}<input type="file" accept=".json,application/json" class="sr-only" @change="chooseImport" /></label>
          </div>
        </section>
        <section class="q-card flex flex-col p-5">
          <h2 class="font-semibold">{{ $t("sync.pairTitle") }}</h2>
          <p class="mt-1.5 mb-4 flex-1 leading-relaxed text-muted">{{ $t("sync.pairBody") }}</p>
          <button v-if="sync.status?.backend.kind === 'webdav'" class="q-btn" @click="pairWarning = true"><QrCode :size="15" />{{ $t("sync.showCode") }}</button>
          <form v-else class="flex gap-2" @submit.prevent="pair"><input v-model="pairInput" class="q-input" type="password" autocomplete="off" :placeholder="$t('sync.pasteCode')" :aria-label="$t('sync.pasteCode')" /><button class="q-btn h-[38px]!" :disabled="!pairInput || !!busy">{{ $t("sync.pair") }}</button><button v-if="ui.info.mobile" type="button" class="q-btn h-[38px]!" :disabled="!!busy" @click="scan"><QrCode :size="15" />{{ $t("sync.scan") }}</button></form>
        </section>
      </div>
    </div>

    <AppDialog :open="!!fileMode" width="440px" :title="$t(fileMode === 'export' ? 'sync.exportTitle' : 'sync.importTitle')" :description="$t(fileMode === 'export' ? 'sync.exportBody' : 'sync.importBody')" @update:open="fileMode = null">
      <form id="file-form" @submit.prevent="runFile"><Field :label="$t('sync.passphrase')"><input v-model="filePass" class="q-input" type="password" required minlength="8" autofocus autocomplete="off" /></Field></form>
      <template #footer><button class="q-btn" @click="fileMode = null">{{ $t("common.cancel") }}</button><button class="q-btn q-btn-primary" type="submit" form="file-form" :disabled="!!busy">{{ $t("common.continue") }}</button></template>
    </AppDialog>
    <AppDialog v-model:open="pairWarning" width="440px" :title="$t('sync.warnTitle')" :description="$t('sync.warnBody')">
      <template #footer><button class="q-btn" @click="pairWarning = false">{{ $t("common.cancel") }}</button><button class="q-btn q-btn-primary" @click="showPairing">{{ $t("sync.showCode") }}</button></template>
    </AppDialog>
    <AppDialog :open="!!pairing" width="400px" :title="$t('sync.pairTitle')" :description="$t('sync.scanBody')" @update:open="pairing = null">
      <img v-if="pairing" :src="pairing.image" alt="QR" class="mx-auto w-full max-w-72 rounded-xl" style="image-rendering: pixelated" />
      <input class="q-input mt-4 font-mono text-xs!" readonly :value="pairing?.code" :aria-label="$t('sync.pasteCode')" @focus="($event.target as HTMLInputElement).select()" />
    </AppDialog>
  </div>
</template>
