<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import { ArchiveRestore, ArrowDown } from "@lucide/vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { dockerFor } from "@/lib/api";
import { backupRows, reviewBackup, type BackupRow } from "@/lib/containerBackups";
import { containerName, type Container } from "@/lib/docker";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import { useSudoStore } from "@/stores/sudo";
import { useToastStore } from "@/stores/toasts";

const props = defineProps<{target:string; host:string; containers:Container[]}>();
const emit = defineEmits<{ close:[]; refresh:[] }>();
const { t } = useI18n();
const ui = useUiStore(), sudo = useSudoStore(), toast = useToastStore();
const target = props.target;
const call = dockerFor(target, useDataStore().hosts);
const rows = computed(() => backupRows(props.containers));
const review = shallowRef<Awaited<ReturnType<typeof reviewBackup>>>();
const reading = ref(false), writing = ref(false), error = ref("");
let active = true;
onBeforeUnmount(() => { active = false; review.value = undefined; });

async function inspect(row:BackupRow) {
  if (!row.linked || reading.value || writing.value) return;
  reading.value = true;
  error.value = "";
  try {
    const checked = await sudo.run(target, async () => active ? reviewBackup(call,target,row,()=>active) : undefined);
    if (active) review.value = checked;
  } catch {
    if (active) error.value = t("pro.backupUnavailable");
  } finally { reading.value = false; }
}
async function restore() {
  if (!review.value || writing.value) return;
  writing.value = true;
  ui.jobs++;
  try {
    const retained = await review.value.restore();
    if (active) {
      toast.success(t("pro.backupDone",{name:retained}));
      emit("close");
    }
  } catch (e) {
    // A response can be lost after a successful rename. Never replay a write.
    if (active) {
      review.value = undefined;
      error.value = t(e instanceof Error && e.message === "configStale" ? "pro.backupChanged" : "pro.backupFailure");
    }
  } finally {
    ui.jobs--;
    writing.value = false;
    if (active) emit("refresh");
  }
}
</script>
<template>
  <AppDialog :open="true" width="700px" :title="$t('pro.backups')" :description="host" @update:open="!writing && emit('close')">
    <div v-if="review" class="grid gap-3" data-selectable>
      <p class="rounded-xl bg-warning/10 p-3 leading-relaxed text-warning">{{ $t('pro.backupRisk') }}</p>
      <div v-for="(item,i) in [review.current,review.backup]" :key="item.id">
        <ArrowDown v-if="i" class="mx-auto mb-2 text-muted" :size="16" />
        <div class="rounded-xl border border-line p-3 text-xs" :class="{'bg-accent/5':i}">
          <p class="mb-1 text-muted">{{ $t(i ? 'pro.backupRestore' : 'pro.backupRetain') }}</p>
          <strong class="break-all text-sm">{{ item.name }} · {{ item.image }}</strong>
          <p class="mt-1 break-all font-mono text-muted">ID · {{ item.id }}<br />{{ item.imageId }}</p>
        </div>
      </div>
      <dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-xs">
        <dt class="text-muted">{{ $t('pro.restartPolicy') }}</dt>
        <dd>{{ review.policy.Name }}{{ review.policy.Name === 'on-failure' ? ':'+review.policy.MaximumRetryCount : '' }}</dd>
        <dt class="text-muted">{{ $t('pro.configNetwork') }}</dt><dd>{{ review.fields.network }}</dd>
        <dt class="text-muted">{{ $t('pro.configPorts') }}</dt><dd class="whitespace-pre-line">{{ review.fields.ports || '—' }}</dd>
        <dt class="text-muted">{{ $t('pro.backupBinds') }}</dt><dd class="break-all whitespace-pre-line">{{ review.fields.mounts || '—' }}</dd>
      </dl>
    </div>
    <div v-else class="grid gap-3">
      <p class="text-xs leading-relaxed text-muted">{{ $t('pro.backupHint') }}</p>
      <p v-if="error" role="alert" class="text-danger">{{ error }}</p>
      <p v-if="!rows.length" class="py-8 text-center text-muted">{{ $t('pro.backupEmpty') }}</p>
      <article v-for="row in rows" :key="row.backup.Id" class="flex flex-wrap items-center gap-3 rounded-xl border border-line p-3">
        <div class="min-w-0 flex-1 basis-60 break-all" data-selectable>
          <p class="font-semibold">{{ containerName(row.backup) }}</p>
          <p class="mt-1 text-xs text-muted">{{ row.backup.Image }} · {{ row.backup.Id.slice(0,12) }} · {{ row.backup.Status }}</p>
          <p v-if="row.linked && row.current" class="mt-1 text-xs text-accent">{{ $t('pro.backupLive') }} · {{ containerName(row.current) }} · {{ row.current.Id.slice(0,12) }}</p>
          <p v-else class="mt-1 text-xs text-muted">{{ $t('pro.backupReadOnly') }}</p>
        </div>
        <button v-if="row.linked" class="q-btn" :disabled="reading" @click="inspect(row)"><ArchiveRestore :size="15" />{{ $t('pro.backupReview') }}</button>
      </article>
    </div>
    <template #footer>
      <span v-if="reading || writing" class="mr-auto self-center text-accent">{{ $t('pro.busy') }}</span>
      <button class="q-btn" :disabled="writing" @click="review ? review=undefined : emit('close')">{{ $t(review ? 'common.cancel' : 'window.close') }}</button>
      <button v-if="review" class="q-btn q-btn-primary" :disabled="writing" @click="restore">{{ $t('pro.backupConfirm') }}</button>
    </template>
  </AppDialog>
</template>
