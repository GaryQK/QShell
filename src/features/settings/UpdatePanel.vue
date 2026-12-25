<script setup lang="ts">
import { ArrowUpRight, CheckCircle2, Download, LoaderCircle, RefreshCw, ShieldCheck } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { formatBytes } from "@/lib/format";
import { useSessionStore } from "@/stores/sessions";
import { useSettingsStore } from "@/stores/settings";
import { useToastStore } from "@/stores/toasts";
import { useTransferStore } from "@/stores/transfers";
import { useUiStore } from "@/stores/ui";
import { useUpdateStore } from "@/stores/updates";

const ui = useUiStore();
const updates = useUpdateStore();
const settings = useSettingsStore();
const sessions = useSessionStore();
const transfers = useTransferStore();
const toasts = useToastStore();
const { locale } = useI18n();
// Give immediate feedback for visible work. Native code also checks background
// jobs and the vault at install time, including when the window is closing.
const blocked = computed(() => sessions.items.some(s => s.status === "connecting" || s.status === "open") || transfers.active.length > 0);
const checked = computed(() => new Date(updates.checkedAt).toLocaleString(locale.value));
const percent = computed(() => updates.progress.total ? Math.min(100, Math.floor(100 * updates.progress.downloaded / updates.progress.total)) : undefined);
const releases = () => openUrl("https://github.com/GaryQK/QShell/releases").catch(toasts.error);
</script>

<template>
  <div class="space-y-5">
    <section class="rounded-2xl border border-line bg-canvas/35 p-5">
      <div class="flex flex-wrap items-center justify-between gap-4">
        <div class="flex items-center gap-3">
          <div class="grid size-11 place-items-center rounded-xl bg-accent/10 text-accent"><ShieldCheck :size="24" /></div>
          <div>
            <h3 class="text-base font-semibold">QShell <span class="font-mono text-accent">v{{ ui.info.version }}</span></h3>
            <p class="text-xs text-muted">{{ $t('updates.current') }} · {{ ui.info.os }} {{ ui.info.arch }}</p>
          </div>
        </div>
        <button class="q-btn" :disabled="updates.busy || updates.phase === 'ready'" @click="updates.check()">
          <RefreshCw :size="15" :class="{ 'animate-spin': updates.phase === 'checking' }" />
          {{ $t(updates.phase === 'checking' ? 'updates.checking' : 'updates.check') }}
        </button>
      </div>
      <div class="mt-4 flex flex-wrap items-center gap-2 text-xs text-muted" aria-live="polite">
        <span v-if="updates.phase === 'latest' && !updates.error" class="flex items-center gap-1 text-success"><CheckCircle2 :size="14" />{{ $t('updates.latest') }}</span>
        <span v-if="updates.checkedAt">{{ $t('updates.last', { time: checked }) }}</span>
        <button class="ml-auto flex items-center gap-1 hover:text-accent" @click="releases">{{ $t('updates.releases') }}<ArrowUpRight :size="14" /></button>
      </div>
      <p v-if="updates.error" role="alert" class="mt-3 text-sm text-danger">{{ $t(`updates.${updates.error}`) }}</p>
    </section>

    <section v-if="updates.available" class="space-y-3 rounded-2xl border border-accent/30 bg-accent/5 p-5">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <h3 class="font-semibold text-accent">{{ $t('updates.new', { version: updates.available.version }) }}</h3>
        <button v-if="!updates.available.installable" class="q-btn q-btn-primary" @click="releases">{{ $t('updates.releases') }}</button>
        <button v-else-if="updates.phase === 'available'" class="q-btn q-btn-primary" @click="updates.download()"><Download :size="16" />{{ $t('updates.download') }}</button>
        <button v-else-if="updates.phase === 'ready'" class="q-btn q-btn-primary" :disabled="blocked" @click="updates.install()">{{ $t('updates.install') }}</button>
        <span v-else-if="updates.phase === 'installing'" class="flex items-center gap-2"><LoaderCircle class="animate-spin" :size="15" />{{ $t('updates.installing') }}</span>
      </div>
      <p v-if="!updates.available.installable" class="text-sm text-muted">{{ $t('updates.manual') }}</p>
      <div v-if="updates.phase === 'downloading'">
        <div class="flex items-center justify-between gap-2 text-xs"><span>{{ $t('updates.downloading') }}</span><span>{{ formatBytes(updates.progress.downloaded) }} <template v-if="percent !== undefined">· {{ percent }}%</template></span></div>
        <progress class="mt-2 h-1.5 w-full accent-(--q-accent)" max="100" :value="percent" :aria-label="$t('updates.downloading')" />
      </div>
      <div v-if="updates.phase === 'ready'" class="text-sm">
        <p class="text-success">{{ $t('updates.ready') }}</p>
        <p class="mt-1 text-muted">{{ $t(blocked ? 'updates.active' : 'updates.save') }}</p>
      </div>
      <div v-if="updates.available.notes">
        <p class="mb-1 text-xs font-medium text-muted">{{ $t('updates.notes') }}</p>
        <p class="max-h-36 overflow-auto text-sm whitespace-pre-wrap break-words" data-selectable>{{ updates.available.notes }}</p>
      </div>
    </section>

    <div class="divide-y divide-line">
      <div class="flex items-center justify-between gap-4 py-3">
        <div><p class="font-medium">{{ $t('updates.autoCheck') }}</p><p class="mt-1 text-xs text-muted">{{ $t('updates.checkHint') }}</p></div>
        <button class="switch shrink-0" role="switch" :aria-checked="settings.values.autoCheckUpdates" :aria-label="$t('updates.autoCheck')" @click="settings.values.autoCheckUpdates = !settings.values.autoCheckUpdates" />
      </div>
      <div v-if="!ui.info.mobile" class="flex items-center justify-between gap-4 py-3" :class="{ 'opacity-50': !settings.values.autoCheckUpdates }">
        <div><p class="font-medium">{{ $t('updates.autoDownload') }}</p><p class="mt-1 text-xs text-muted">{{ $t('updates.downloadHint') }}</p></div>
        <button class="switch shrink-0" role="switch" :disabled="!settings.values.autoCheckUpdates" :aria-checked="settings.values.autoCheckUpdates && settings.values.autoDownloadUpdates" :aria-label="$t('updates.autoDownload')" @click="settings.values.autoDownloadUpdates = !settings.values.autoDownloadUpdates" />
      </div>
      <div v-if="!ui.info.mobile" class="flex items-center justify-between gap-4 py-3">
        <div><p class="font-medium">{{ $t('updates.installOnExit') }}</p><p class="mt-1 text-xs text-muted">{{ $t('updates.exitHint') }}</p></div>
        <button class="switch shrink-0" role="switch" :aria-checked="updates.installOnExit" :aria-label="$t('updates.installOnExit')" @click="updates.installOnExit = !updates.installOnExit" />
      </div>
    </div>
  </div>
</template>
