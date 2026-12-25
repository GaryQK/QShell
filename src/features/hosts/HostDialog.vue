<script setup lang="ts">
import { FileKey2 } from "@lucide/vue";
import { computed, reactive, ref, watch } from "vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import Field from "@/components/ui/Field.vue";
import type { AuthKind, Host, HostInput } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useSessionStore } from "@/stores/sessions";
import { errorText } from "@/stores/toasts";

const open = defineModel<boolean>("open", { required: true });
const props = defineProps<{ host: Host | null }>();
const data = useDataStore();
const sessions = useSessionStore();

const authKinds: AuthKind[] = ["password", "key", "agent", "ask"];
const form = reactive({
  name: "", address: "", port: 22, username: "root", auth: "password" as AuthKind, group: "", tags: "",
  note: "", proxy: "inherit", jumpHostId: "", password: "", privateKey: "", passphrase: "",
});
const busy = ref(false);
const error = ref("");
const jumpChoices = computed(() => data.hosts.filter((h) => h.id !== props.host?.id));
const secretHint = computed(() => !!props.host?.hasSecret && props.host.auth === form.auth);

watch(open, (isOpen) => {
  const h = props.host;
  Object.assign(form, {
    name: h?.name ?? "", address: h?.address ?? "", port: h?.port ?? 22, username: h?.username ?? "root",
    auth: h?.auth ?? "password", group: h?.group ?? "", tags: h?.tags.join(", ") ?? "", note: h?.note ?? "",
    proxy: h?.proxy ?? "inherit", jumpHostId: h?.jumpHostId ?? "", password: "", privateKey: "", passphrase: "",
  });
  if (isOpen) error.value = "";
});

async function readKey(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  if (file && file.size < 64 * 1024) form.privateKey = await file.text();
  input.value = "";
}

async function save(connect: boolean) {
  busy.value = true;
  error.value = "";
  // Blank secret fields are left out, which keeps the stored values.
  const input: HostInput = {
    id: props.host?.id,
    name: form.name, address: form.address, port: Number(form.port) || 0, username: form.username,
    auth: form.auth, group: form.group, note: form.note, proxy: form.proxy,
    tags: form.tags.split(/[,，]/).map((t) => t.trim()).filter(Boolean),
    favorite: props.host?.favorite ?? false,
    jumpHostId: form.jumpHostId || null,
    password: (form.auth === "password" && form.password) || undefined,
    privateKey: (form.auth === "key" && form.privateKey) || undefined,
    passphrase: (form.auth === "key" && form.passphrase) || undefined,
  };
  try {
    const host = await data.saveHost(input);
    open.value = false;
    if (connect) sessions.openHost(host);
  } catch (e) {
    error.value = errorText(e);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <AppDialog v-model:open="open" :title="$t(host ? 'host.edit' : 'hosts.add')" width="600px">
    <form id="host-form" class="grid grid-cols-6 gap-x-3 gap-y-4" @submit.prevent="save(false)">
      <Field :label="$t('host.address')" class="col-span-4"><input v-model="form.address" class="q-input font-mono" required autofocus autocapitalize="off" spellcheck="false" placeholder="192.168.1.10" /></Field>
      <Field :label="$t('host.port')" class="col-span-2"><input v-model="form.port" class="q-input font-mono" type="number" min="1" max="65535" required /></Field>
      <Field :label="$t('host.username')" class="col-span-3"><input v-model="form.username" class="q-input font-mono" required autocapitalize="off" spellcheck="false" /></Field>
      <Field :label="$t('host.name')" class="col-span-3"><input v-model="form.name" class="q-input" :placeholder="form.address || $t('host.namePlaceholder')" /></Field>

      <div class="col-span-6">
        <span class="mb-1.5 block text-xs font-medium text-muted">{{ $t("host.auth") }}</span>
        <div class="grid grid-cols-2 gap-1 rounded-xl border border-line bg-hover p-1 sm:grid-cols-4" role="radiogroup">
          <button v-for="kind in authKinds" :key="kind" type="button" role="radio" :aria-checked="form.auth === kind" class="h-8 rounded-lg transition-colors" :class="form.auth === kind ? 'bg-raised font-medium shadow' : 'text-muted hover:text-text'" @click="form.auth = kind">
            {{ $t(`host.authKind.${kind}`) }}
          </button>
        </div>
      </div>

      <Field v-if="form.auth === 'password'" :label="$t('host.password')" :hint="$t(secretHint ? 'host.keepSecret' : 'host.passwordHint')" class="col-span-6">
        <input v-model="form.password" class="q-input" type="password" autocomplete="new-password" />
      </Field>
      <template v-else-if="form.auth === 'key'">
        <div class="col-span-6">
          <div class="mb-1.5 flex items-center justify-between text-xs">
            <label for="private-key" class="font-medium text-muted">{{ $t("host.privateKey") }}</label>
            <label class="flex cursor-pointer items-center gap-1.5 text-accent hover:underline">
              <FileKey2 :size="14" />{{ $t("host.chooseKey") }}<input type="file" class="sr-only" @change="readKey" />
            </label>
          </div>
          <textarea id="private-key" v-model="form.privateKey" class="q-input h-28! resize-none py-2.5 font-mono text-[11.5px]" spellcheck="false" :placeholder="secretHint ? $t('host.keepSecret') : '-----BEGIN OPENSSH PRIVATE KEY-----'" />
        </div>
        <Field :label="$t('host.passphrase')" :hint="$t('host.passphraseHint')" class="col-span-6"><input v-model="form.passphrase" class="q-input" type="password" autocomplete="new-password" /></Field>
      </template>
      <p v-else class="col-span-6 leading-relaxed text-muted">{{ $t(form.auth === "agent" ? "host.agentHint" : "host.askHint") }}</p>

      <Field :label="$t('host.group')" class="col-span-3">
        <input v-model="form.group" class="q-input" list="host-groups" />
        <datalist id="host-groups"><option v-for="group in data.groups" :key="group" :value="group" /></datalist>
      </Field>
      <Field :label="$t('host.tags')" class="col-span-3"><input v-model="form.tags" class="q-input" :placeholder="$t('host.tagsPlaceholder')" /></Field>
      <Field :label="$t('host.proxy')" class="col-span-3" :hint="form.jumpHostId ? $t('host.proxyWithJump') : ''">
        <select v-model="form.proxy" class="q-input" :disabled="!!form.jumpHostId">
          <option value="inherit">{{ $t("host.proxyInherit") }}</option>
          <option value="direct">{{ $t("host.proxyDirect") }}</option>
          <option v-for="proxy in data.proxies" :key="proxy.id" :value="proxy.id">{{ proxy.name }}</option>
        </select>
      </Field>
      <Field :label="$t('host.jump')" class="col-span-3">
        <select v-model="form.jumpHostId" class="q-input">
          <option value="">{{ $t("host.jumpNone") }}</option>
          <option v-for="item in jumpChoices" :key="item.id" :value="item.id">{{ item.name }}</option>
        </select>
      </Field>
      <Field :label="$t('host.note')" class="col-span-6"><textarea v-model="form.note" class="q-input h-16! resize-none py-2" /></Field>
      <p v-if="error" class="col-span-6 text-danger" role="alert">{{ error }}</p>
    </form>
    <template #footer>
      <button class="q-btn" type="submit" form="host-form" :disabled="busy">{{ $t("common.save") }}</button>
      <button class="q-btn q-btn-primary" :disabled="busy || !form.address" @click="save(true)">{{ $t("host.saveConnect") }}</button>
    </template>
  </AppDialog>
</template>
