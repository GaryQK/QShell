<script setup lang="ts">
import { Gauge, Pencil, Plus, Trash2, Waypoints } from "@lucide/vue";
import { computed, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import { api, type Proxy, type ProxyKind } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { errorText, useToastStore } from "@/stores/toasts";
import { useUiStore } from "@/stores/ui";

const open = defineModel<boolean>("open", { required: true });
const { t } = useI18n();
const data = useDataStore();
const toasts = useToastStore();
const ui = useUiStore();
const editing = ref<Proxy | "new" | null>(null);
const testing = ref("");
const error = ref("");
const form = reactive({ name: "", kind: "socks5" as ProxyKind, address: "", port: 1080, username: "", password: "" });
const kindNames: Record<ProxyKind, string> = { socks5: "SOCKS5", socks4a: "SOCKS4a", http: "HTTP", command: "ProxyCommand" };
const kinds = computed(() => (Object.keys(kindNames) as ProxyKind[]).filter((k) => k !== "command" || !ui.info.mobile));

watch(open, () => (editing.value = null));

function edit(proxy: Proxy | "new") {
  const p = proxy === "new" ? null : proxy;
  Object.assign(form, {
    name: p?.name ?? "", kind: p?.kind ?? "socks5", address: p?.address ?? "127.0.0.1", port: p?.port ?? 1080,
    username: p?.username ?? "", password: "",
  });
  error.value = "";
  editing.value = proxy;
}

async function save() {
  try {
    await api.saveProxy({
      ...form,
      port: Number(form.port) || 0,
      id: editing.value !== "new" ? editing.value?.id : undefined,
      password: form.password || undefined,
    });
    data.edits++;
    await data.refresh();
    editing.value = null;
  } catch (e) {
    error.value = errorText(e);
  }
}

async function guard(action: () => Promise<unknown>) {
  try {
    await action();
    data.edits++;
    await data.refresh();
  } catch (e) {
    toasts.error(e);
  }
}

async function test(proxy: Proxy) {
  testing.value = proxy.id;
  await guard(async () => toasts.success(t("proxy.testOk", { ms: await api.testProxy(proxy.id, "github.com", 22) })));
  testing.value = "";
}
</script>

<template>
  <AppDialog v-model:open="open" :title="$t('proxy.title')" :description="$t('proxy.body')" width="540px">
    <form v-if="editing" class="grid grid-cols-6 gap-x-3 gap-y-4" @submit.prevent="save">
      <Field :label="$t('proxy.kind')" class="col-span-2">
        <select v-model="form.kind" class="q-input"><option v-for="kind in kinds" :key="kind" :value="kind">{{ kindNames[kind] }}</option></select>
      </Field>
      <Field :label="$t('host.name')" class="col-span-4"><input v-model="form.name" class="q-input" /></Field>
      <Field v-if="form.kind === 'command'" :label="$t('ops.command')" :hint="$t('proxy.commandHint')" class="col-span-6"><input v-model="form.address" class="q-input font-mono" required spellcheck="false" placeholder="cloudflared access ssh --hostname %h" /></Field>
      <template v-else>
      <Field :label="$t('host.address')" class="col-span-4"><input v-model="form.address" class="q-input font-mono" required spellcheck="false" /></Field>
      <Field :label="$t('host.port')" class="col-span-2"><input v-model="form.port" class="q-input font-mono" type="number" min="1" max="65535" required /></Field>
      <Field :label="$t('proxy.username')" class="col-span-3"><input v-model="form.username" class="q-input" autocomplete="off" /></Field>
      <Field v-if="form.kind !== 'socks4a'" :label="$t('host.password')" class="col-span-3" :hint="editing !== 'new' && editing.hasPassword ? $t('host.keepSecret') : ''">
        <input v-model="form.password" class="q-input" type="password" autocomplete="new-password" />
      </Field>
      </template>
      <p v-if="error" class="col-span-6 text-danger" role="alert">{{ error }}</p>
      <div class="col-span-6 flex justify-end gap-2">
        <button type="button" class="q-btn" @click="editing = null">{{ $t("common.cancel") }}</button>
        <button class="q-btn q-btn-primary">{{ $t("common.save") }}</button>
      </div>
    </form>
    <template v-else>
      <Field :label="$t('proxy.default')" :hint="$t('proxy.defaultHint')">
        <select class="q-input" :value="data.defaultProxy ?? ''" @change="guard(() => api.setDefaultProxy(($event.target as HTMLSelectElement).value || null))">
          <option value="">{{ $t("host.proxyDirect") }}</option>
          <option v-for="proxy in data.proxies" :key="proxy.id" :value="proxy.id">{{ proxy.name }}</option>
        </select>
      </Field>
      <ul class="mt-5 space-y-2">
        <li v-for="proxy in data.proxies" :key="proxy.id" class="q-card flex items-center gap-3 px-4 py-3">
          <Waypoints :size="18" class="shrink-0 text-accent" />
          <div class="min-w-0 flex-1">
            <p class="truncate font-medium">{{ proxy.name }}</p>
            <p class="truncate font-mono text-[11.5px] text-muted">{{ kindNames[proxy.kind] }} {{ proxy.address }}{{ proxy.kind === "command" ? "" : `:${proxy.port}` }}</p>
          </div>
          <button class="icon-btn" :title="$t('proxy.test')" :aria-label="$t('proxy.test')" :disabled="!!testing" @click="test(proxy)"><Gauge :size="16" :class="{ 'animate-pulse': testing === proxy.id }" /></button>
          <button class="icon-btn" :title="$t('common.edit')" :aria-label="$t('common.edit')" @click="edit(proxy)"><Pencil :size="15" /></button>
          <button class="icon-btn hover:text-danger!" :title="$t('common.delete')" :aria-label="$t('common.delete')" @click="guard(() => api.deleteProxy(proxy.id))"><Trash2 :size="15" /></button>
        </li>
      </ul>
      <button class="q-btn mt-3 w-full border-dashed!" @click="edit('new')"><Plus :size="16" />{{ $t("proxy.add") }}</button>
    </template>
  </AppDialog>
</template>
