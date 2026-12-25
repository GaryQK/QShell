<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, savedTarget } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import type { ComposeAction, Project } from "@/lib/docker";
import { useUiStore } from "@/stores/ui";
import { useSudoStore } from "@/stores/sudo";
import { errorText, useToastStore } from "@/stores/toasts";
import { useI18n } from "vue-i18n";
const props=defineProps<{target:string;project?:Project;action?:ComposeAction;host:string;existing:string[]}>();
const emit=defineEmits<{close:[];refresh:[];result:[{title:string;text:string}]}>();
const target=props.target;
const hostRecord = useDataStore().hosts.find(h => h.id === target);
const expected = hostRecord && savedTarget(hostRecord);
const operation = props.action ?? "up";
let active = true;
onBeforeUnmount(() => { active = false; });
const { t }=useI18n();
const ui=useUiStore();
const sudo=useSudoStore();
const toast=useToastStore();
const name=ref(props.project?.name ?? "");
const directory=ref(props.project?.directory ?? "");
const yaml=ref("services:\n  web:\n    image: nginx:alpine\n    ports:\n      - '127.0.0.1:8080:80'\n");
const busy=ref(false);
const saved=ref(!!props.project);
const valid=ref(false);
const error=ref("");
const project = computed(()=>props.project ?? {name:name.value,directory:directory.value,files:[directory.value.replace(/\/+$/,"")+"/compose.yaml"]});
watch([name,directory,yaml],()=>{valid.value=false;error.value="";});
async function run(action: "validate" | "save" | ComposeAction) {
  if (busy.value) return;
  busy.value=true;
  ui.jobs++;
  error.value="";
  try {
    if (!saved.value && props.existing.includes(name.value)) throw Error("Project already exists");
    if (!saved.value) {
      const ok=await sudo.run(target,async()=>{
        if (!active) return false;
        await api.prepareCompose(target,name.value,directory.value,yaml.value,action==="save",expected);
        return true;
      });
      if (!ok) return;
      saved.value=action==="save";
      valid.value=true;
    } else {
      const done=await sudo.run(target,async()=>{
        if (active) return api.compose(target,project.value,action,expected);
      });
      if (done===undefined || !active) return;
      if (action==="validate") valid.value=true;
      else {
        const title = name.value + " · " + t("docker."+action);
        toast.success(title);
        if (done.trim()) emit("result", { title, text: done });
        emit("refresh");
        emit("close");
      }
    }
  } catch(e) {
    error.value=errorText(e);
    valid.value=false;
    if (active && saved.value && action !== "validate") emit("refresh");
  }
  finally {busy.value=false; ui.jobs--;}
}
</script>
<template>
  <AppDialog :open="true" width="720px" :title="(project.name || $t('pro.newProject'))+' · '+host" :description="$t(!saved ? 'pro.composeHelp' : 'pro.compose_' + operation)" @update:open="!busy && emit('close')">
    <fieldset v-if="!saved" class="grid gap-3" :disabled="busy">
      <label>{{ $t('host.name') }}<input v-model.trim="name" class="q-input" placeholder="my-project" /></label>
      <label>{{ $t('pro.composeDir') }}<input v-model.trim="directory" class="q-input" placeholder="/volume1/docker/my-project" /></label>
      <textarea v-model="yaml" class="q-input h-64! font-mono text-xs!" spellcheck="false" aria-label="compose.yaml" />
    </fieldset>
    <div v-else class="space-y-2 break-all font-mono text-xs" data-selectable><p>{{ project.directory }}</p><p v-for="file in project.files" :key="file">{{ file }}</p></div>
    <div v-if="props.project" class="mt-3 space-y-2 text-xs">
      <p class="text-muted">{{ $t('pro.projectScope') }}</p>
      <p class="break-all font-mono">{{ [...new Set(props.project.containers.map(c => c.Labels["com.docker.compose.service"] || c.Names[0]))].join(", ") }}</p>
    </div>
    <p v-if="saved" class="mt-3 text-xs text-warning">{{ $t('pro.deployHint') }}</p>
    <p v-if="busy" class="mt-3 text-accent">{{ $t('pro.busy') }}</p>
    <p v-else-if="error" class="mt-3 whitespace-pre-wrap text-danger">{{ error }}</p>
    <p v-else-if="valid" class="mt-3 text-success">{{ $t('pro.valid') }}</p>
    <template #footer>
      <button class="q-btn" :disabled="busy" @click="emit('close')">{{ $t('common.cancel') }}</button>
      <button v-if="saved && operation !== 'up'" class="q-btn" :class="operation === 'down' ? 'text-danger!' : 'q-btn-primary'" :disabled="busy" @click="run(operation)">{{ $t('pro.confirmProject', { action: $t('docker.'+operation) }) }}</button>
      <button v-else-if="!valid" class="q-btn q-btn-primary" :disabled="busy || !name || !directory" @click="run('validate')">{{ $t('pro.validate') }}</button>
      <button v-else-if="!saved" class="q-btn q-btn-primary" :disabled="busy" @click="run('save')">{{ $t('pro.createProject') }}</button>
      <button v-else class="q-btn q-btn-primary" :disabled="busy" @click="run('up')">{{ $t('pro.deploy') }}</button>
    </template>
  </AppDialog>
</template>
