<script setup lang="ts">
import { Bell, ArrowUpCircle, Keyboard, ShieldCheck } from "@lucide/vue";
import { useSessionStore } from "@/stores/sessions";
import { useUpdateStore } from "@/stores/updates";
import { useUiStore } from "@/stores/ui";

import { useMonitorStore } from "@/stores/monitors";
import { computed } from "vue";
import { useNasHealthStore } from "@/stores/nasHealth";
const nas = useNasHealthStore();
const monitors = useMonitorStore();
const unread = computed(() => monitors.unread + nas.unread);
const ui = useUiStore();
const updates = useUpdateStore();
const sessions = useSessionStore();
</script>

<template>
  <footer class="flex h-7 shrink-0 items-center gap-4 border-t border-line px-4 text-[11.5px] text-muted">
    <span class="flex items-center gap-1.5">
      <ShieldCheck :size="13" class="text-success" />{{ $t("status.protected") }}
    </span>
    <span>{{ $t("status.sessions", { n: sessions.openCount }) }}</span>
    <button v-if="monitors.cards.length || nas.alarms.length" class="flex items-center gap-1.5 hover:text-accent" :class="{ 'text-danger': unread || monitors.offline }" @click="ui.showBoard = true; ui.view = 'ops'">
      <Bell :size="13" />{{ $t('ops.board') }}<template v-if="monitors.cards.length"> · {{ monitors.cards.length }}</template>
      <span v-if="unread">{{ $t('pro.unreadAlerts',{ n:unread }) }}</span>
      <span v-if="monitors.offline">{{ $t('pro.noSignal',{ n:monitors.offline }) }}</span>
    </button>
    <button class="ml-auto flex items-center gap-1.5 hover:text-accent" @click="ui.shortcutsOpen = true"><Keyboard :size="14" />{{ $t('settings.keys') }} <kbd>F1</kbd></button>
    <button class="flex items-center gap-1.5 font-mono hover:text-accent" :title="$t('settings.updates')" @click="updates.open()">
      <span v-if="updates.available" class="flex items-center gap-1 font-sans text-accent"><ArrowUpCircle :size="14" />{{ $t('updates.new', { version: updates.available.version }) }}</span>
      <template v-else>v{{ ui.info.version }} {{ ui.info.os }} {{ ui.info.arch }}</template>
    </button>
  </footer>
</template>
