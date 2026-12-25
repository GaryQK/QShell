<script setup lang="ts">
import { Play, Pause, RotateCw, ArrowDownToLine, ArrowUpFromLine, X } from "@lucide/vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { errorText } from "@/stores/toasts";
import { useTransferStore, type Transfer } from "@/stores/transfers";

const transfers = useTransferStore();

const percent = (t: Transfer) => (t.state === "done" ? 100 : t.total ? Math.min(100, (t.done / t.total) * 100) : 0);
</script>

<template>
  <section v-if="transfers.items.length" class="shrink-0 border-t border-line bg-surface">
    <header class="flex h-10 items-center gap-2 px-4">
      <h2 class="font-semibold">{{ $t("transfers.title") }}</h2>
      <span v-if="transfers.active.length" class="rounded-full bg-accent/15 px-2 text-[11px] text-accent">{{ transfers.active.length }}</span>
      <button class="ml-auto text-xs text-muted hover:text-text" @click="transfers.clear()">{{ $t("transfers.clear") }}</button>
    </header>
    <ul class="max-h-44 overflow-y-auto px-2 pb-2">
      <li v-for="item in transfers.items" :key="item.id" class="flex items-center gap-3 rounded-lg px-2 py-1.5">
        <component :is="item.direction === 'upload' ? ArrowUpFromLine : ArrowDownToLine" :size="15" class="shrink-0" :class="item.state === 'failed' ? 'text-danger' : item.state === 'done' ? 'text-success' : 'text-accent'" />
        <div class="min-w-0 flex-1">
          <div class="flex items-baseline gap-3">
            <span class="min-w-0 flex-1 truncate">{{ item.name }}</span>
            <span v-if="item.resumes" class="shrink-0 text-xs text-accent">{{ $t('pro.resumeCount', { count: item.resumes }) }}</span>
            <span v-if="item.recoverable && ['queued','running','paused'].includes(item.state)" class="text-xs text-accent" :title="$t('pro.savedDownloadHint')">{{ $t('pro.recoverable') }}</span>
            <span class="shrink-0 text-[11.5px] text-muted tabular-nums">
              <template v-if="item.state === 'running' && item.checking">{{ $t('pro.checkingBytes') }} · {{ formatBytes(item.checking) }}</template>
              <template v-else-if="item.state === 'running'">{{ formatBytes(item.done) }} / {{ formatBytes(item.total) }}<template v-if="item.speed">, {{ formatBytes(item.speed) }}/s</template></template>
              <span v-else-if="item.state === 'paused'">{{ $t('pro.paused') }} · {{ formatBytes(item.done) }}</span>
              <span v-else-if="item.state === 'failed'" class="text-danger">{{ errorText(item.error) }}</span>
              <template v-else>{{ $t(`transfers.${item.state}`) }}</template>
            </span>
          </div>
          <div v-if="item.state === 'running'" class="mt-1.5 h-1 overflow-hidden rounded-full bg-hover" role="progressbar" :aria-valuenow="Math.round(percent(item))">
            <div class="h-full rounded-full bg-accent transition-[width] duration-200" :style="{ width: `${percent(item)}%` }" />
          </div>
        </div>
        <button v-if="item.state === 'running' || item.state === 'paused'" class="icon-btn size-7!" :title="$t(item.state === 'paused' ? 'pro.resume' : 'docker.pause')" @click="api.pauseTransfer(item.id,item.state !== 'paused')"><component :is="item.state === 'paused'? Play : Pause" :size="14" /></button>
        <button v-if="item.state === 'failed' && item.request && item.error?.code !== 'exists'" class="icon-btn" :title="$t('common.retry')" @click="transfers.retry(item)"><RotateCw :size="14" /></button>
        <button v-if="item.state === 'paused' || item.state === 'running' || item.state === 'queued'" class="icon-btn size-7!" :title="$t(item.recoverable ? 'pro.stopKeep' : 'transfers.cancel')" :aria-label="$t(item.recoverable ? 'pro.stopKeep' : 'transfers.cancel')" @click="api.cancelTransfer(item.id)"><X :size="14" /></button>
      </li>
    </ul>
    <AppDialog v-if="transfers.conflict" :key="transfers.conflict.id" :open="true" width="440px" :title="$t('transfers.existsTitle', { name: transfers.conflict.name })" :description="$t(transfers.conflict.request?.paneToken ? 'pro.paneConflict' : 'transfers.existsBody')" @update:open="transfers.resolve(transfers.conflict!.id, null)">
      <template #footer>
        <button class="q-btn" @click="transfers.resolve(transfers.conflict!.id, null)">{{ $t("transfers.skip") }}</button>
        <button v-if="!transfers.conflict.request?.paneToken" class="q-btn" @click="transfers.resolve(transfers.conflict!.id, 'overwrite')">{{ $t("files.overwrite") }}</button>
        <button class="q-btn q-btn-primary" @click="transfers.resolve(transfers.conflict!.id, 'rename')">{{ $t("transfers.keepBoth") }}</button>
      </template>
    </AppDialog>
  </section>
</template>
