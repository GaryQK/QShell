<script setup lang="ts">
import { ref, reactive } from "vue";
import { useI18n } from "vue-i18n";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api } from "@/lib/api";
import { containerName, type Container } from "@/lib/docker";
import { creationPlan } from "@/lib/containerPlan";
import { useUiStore } from "@/stores/ui";
import { errorText, useToastStore } from "@/stores/toasts";
const props=defineProps<{target:string; source?:Container}>();
const emit=defineEmits<{close:[]; refresh:[]}>();
const { t }=useI18n();
const ui=useUiStore();
const toast=useToastStore();
const source=props.source;
const target=props.target;
const name=source ? containerName(source) : "";
const form=reactive({name: source ? name+"-copy" : "",image:source?.Image ?? "",ports:[...new Set(source?.Ports.filter(p=>p.Type==="tcp" && p.PublicPort).map(p=>p.PublicPort+":"+p.PrivatePort))].join("\n"),env:"",restart:"no"});
const start=ref(false);
const busy=ref(false);
const error=ref("");
const createdId=ref("");
async function run(action:()=>Promise<void>) {
  if (busy.value) return;
  busy.value=true; error.value=""; ui.jobs++;
  try { await action(); }
  catch(e) { error.value=errorText(e); }
  finally { busy.value=false; ui.jobs--; emit("refresh"); }
}
async function create() {
  const plan=creationPlan(form);
  const {Id}=await api.docker<{Id:string}>(target,"POST","/containers/create?name="+encodeURIComponent(form.name),plan);
  createdId.value=Id;
  if (start.value) await api.docker(target,"POST","/containers/"+Id+"/start");
  toast.success(t("pro.created")+" · "+form.name);
  emit("close");
}
</script>
<template>
  <AppDialog :open="true" :title="$t(source?'pro.cloneContainer':'pro.newContainer')" :description="$t('pro.containerHelp')" @update:open="!busy && emit('close')">
    <form id="new-container" class="grid gap-3" @submit.prevent="run(create)">
      <label>{{ $t('host.name') }}<input v-model.trim="form.name" class="q-input" required /></label>
      <label>{{ $t('docker.imageName') }}<input v-model.trim="form.image" class="q-input" placeholder="nginx:alpine" required /></label>
      <label>{{ $t('pro.bind') }}<textarea v-model="form.ports" class="q-input font-mono" placeholder="8080:80" /></label>
      <label>{{ $t('pro.env') }}<textarea v-model="form.env" class="q-input font-mono" spellcheck="false" /></label>
      <label>{{ $t('pro.restartPolicy') }}<select v-model="form.restart" class="q-input"><option v-for="r in ['no','unless-stopped','on-failure','always']" :key="r">{{ r }}</option></select></label>
      <label><input v-model="start" type="checkbox" /> {{ $t('pro.autoStart') }}</label>
    </form>
    <p v-if="busy" class="mt-2 text-accent">{{ $t('pro.busy') }}</p>
    <p v-if="error" class="mt-3 break-words text-danger">{{ $t('pro.inspectState') }} {{ error }}</p>
    <template #footer>
      <button class="q-btn" :disabled="busy" @click="emit('close')">{{ $t('window.close') }}</button>
      <button class="q-btn q-btn-primary" form="new-container" :disabled="busy || !!createdId">{{ $t('pro.newContainer') }}</button>
    </template>
  </AppDialog>
</template>
