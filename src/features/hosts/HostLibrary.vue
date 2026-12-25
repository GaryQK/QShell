<script setup lang="ts">
import { ArrowRight, FileInput, Gauge, LayoutGrid, List, Pencil, Plus, Search, Server, Star, Trash2, Waypoints } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useUiStore } from "@/stores/ui";
import Workspaces from "@/features/terminal/Workspaces.vue";
import EmptyState from "@/components/EmptyState.vue";
import AppDialog from "@/components/ui/AppDialog.vue";
import { api, type Host } from "@/lib/api";
import { matchesHost, useDataStore } from "@/stores/data";
import { useSessionStore } from "@/stores/sessions";
import { useToastStore } from "@/stores/toasts";
import ImportDialog from "./ImportDialog.vue";
import ProxyDialog from "./ProxyDialog.vue";

const emit = defineEmits<{ edit: [host: Host | null] }>();
const { t } = useI18n();
const data = useDataStore();
const sessions = useSessionStore();
const ui = useUiStore();
function diagnose(target:string) {
  ui.view = "ops";
  ui.diagnoseTarget = target;
}
const toasts = useToastStore();

const address = ref("");
const password = ref("");
const query = ref("");
const favoritesOnly = ref(false);
const layout = ref<"grid" | "list">("grid");
const proxyOpen = ref(false);
const importOpen = ref(false);
const doomed = ref<Host | null>(null);

/** Milliseconds, "off" when unreachable, or "wait" while measuring. */
const latency = ref<Record<string, number | "off" | "wait">>({});
async function measureAll() {
  const queue = data.hosts.filter((h) => !h.jumpHostId).map((h) => h.id);
  for (const id of queue) latency.value[id] = "wait";
  const worker = async () => {
    for (let id = queue.shift(); id; id = queue.shift()) {
      latency.value[id] = await api.latency(id).then((ms) => ms ?? "off", () => "off" as const);
    }
  };
  await Promise.all(Array.from({ length: 8 }, worker));
}

const favorites = computed(() => data.hosts.filter((h) => h.favorite).length);
const grouped = computed(() => {
  const groups = new Map<string, Host[]>();
  for (const host of data.hosts) {
    if ((favoritesOnly.value && !host.favorite) || !matchesHost(host, query.value)) continue;
    const name = host.group || t("hosts.ungrouped");
    groups.set(name, [...(groups.get(name) ?? []), host]);
  }
  return [...groups];
});

async function quickConnect() {
  try {
    await sessions.quick(address.value, password.value);
    address.value = "";
    password.value = "";
  } catch (e) {
    toasts.error(e);
  }
}

async function guard(action: Promise<unknown>) {
  try {
    await action;
  } catch (e) {
    toasts.error(e);
  }
}

async function confirmDelete() {
  if (doomed.value) await guard(data.deleteHost(doomed.value.id));
  doomed.value = null;
}

/** A stable colour per host, so servers are easy to tell apart. */
function hue(host: Host) {
  let hash = 0;
  for (const c of host.id) hash = (hash * 31 + c.charCodeAt(0)) >>> 0;
  return hash % 360;
}
</script>

<template>
  <div class="h-full overflow-y-auto p-4 md:p-8">
    <div class="mx-auto max-w-5xl">
      <form class="q-card p-5 md:p-6" @submit.prevent="quickConnect">
        <h1 class="text-lg font-semibold">{{ $t("quick.title") }}</h1>
        <p class="mt-1 text-muted">{{ $t("quick.body") }}</p>
        <div class="mt-5 flex flex-col gap-2.5 md:flex-row">
          <input v-model="address" class="q-input font-mono md:flex-[2]" required :placeholder="$t('quick.address')" :aria-label="$t('host.address')" autocapitalize="off" autocomplete="off" spellcheck="false" />
          <input v-model="password" class="q-input md:flex-1" type="password" :placeholder="$t('quick.password')" :aria-label="$t('quick.password')" autocomplete="off" />
          <button class="q-btn q-btn-primary h-[38px]!">{{ $t("quick.connect") }}<ArrowRight :size="16" /></button>
        </div>
      </form>

      <div class="mt-7 flex flex-wrap items-center gap-2">
        <template v-if="data.hosts.length">
          <button class="chip" :aria-pressed="!favoritesOnly" @click="favoritesOnly = false">{{ $t("hosts.all") }}<b>{{ data.hosts.length }}</b></button>
          <button class="chip" :aria-pressed="favoritesOnly" @click="favoritesOnly = true">{{ $t("hosts.favorites") }}<b>{{ favorites }}</b></button>
          <div class="relative ml-1 min-w-40 flex-1">
            <Search :size="14" class="pointer-events-none absolute top-[11px] left-3 text-muted" />
            <input v-model="query" class="q-input h-9! pl-9!" :placeholder="$t('hosts.search')" :aria-label="$t('hosts.search')" />
          </div>
          <button class="q-btn" @click="measureAll"><Gauge :size="15" />{{ $t("hosts.measure") }}</button>
          <button class="icon-btn" :title="$t('hosts.layout')" :aria-label="$t('hosts.layout')" @click="layout = layout === 'grid' ? 'list' : 'grid'">
            <component :is="layout === 'grid' ? List : LayoutGrid" :size="17" />
          </button>
        </template>
        <div class="ml-auto flex gap-2">
          <Workspaces />
          <button class="q-btn" @click="proxyOpen = true"><Waypoints :size="15" />{{ $t("proxy.short") }}</button>
          <button class="q-btn" @click="importOpen = true"><FileInput :size="15" />{{ $t("importer.short") }}</button>
          <button v-if="data.hosts.length" class="q-btn q-btn-primary" @click="emit('edit', null)"><Plus :size="16" /><span class="max-sm:sr-only">{{ $t("hosts.add") }}</span></button>
        </div>
      </div>

      <EmptyState v-if="!data.hosts.length" class="mt-4" :icon="Server" :title="$t('hosts.empty')" :body="$t('hosts.emptyBody')">
        <button class="q-btn q-btn-primary" @click="emit('edit', null)"><Plus :size="16" />{{ $t("hosts.add") }}</button>
      </EmptyState>
      <p v-else-if="!grouped.length" class="py-16 text-center text-muted">{{ $t("hosts.noMatch") }}</p>

      <section v-for="[name, hosts] in grouped" :key="name" class="mt-6">
        <h2 class="mb-2.5 text-xs font-medium text-muted">{{ name }}</h2>
        <div class="grid gap-3" :class="layout === 'grid' ? 'sm:grid-cols-2 xl:grid-cols-3' : ''">
          <article v-for="host in hosts" :key="host.id" class="host-card q-card group relative flex items-center gap-3.5 p-4" :style="{ '--hue': hue(host) }">
            <span class="avatar"><Server :size="18" :stroke-width="1.7" /></span>
            <button class="min-w-0 flex-1 text-left outline-none after:absolute after:inset-0 after:rounded-2xl" @click="sessions.openHost(host)">
              <span class="flex items-center gap-1.5">
                <span class="truncate font-semibold">{{ host.name }}</span>
                <Star v-if="host.favorite" :size="12" class="shrink-0 fill-warning text-warning" />
              </span>
              <span class="mt-0.5 block truncate font-mono text-[11.5px] text-muted">{{ host.username }}@{{ host.address }}{{ host.port === 22 ? "" : `:${host.port}` }}</span>
              <span v-if="host.tags.length || latency[host.id]" class="mt-2 flex flex-wrap gap-1">
                <span v-if="latency[host.id]" class="rounded-md bg-hover px-1.5 py-0.5 text-[10.5px] tabular-nums" :class="latency[host.id] === 'off' ? 'text-danger' : latency[host.id] === 'wait' ? 'animate-pulse text-muted' : Number(latency[host.id]) < 150 ? 'text-success' : 'text-warning'">{{ latency[host.id] === "off" ? $t("hosts.unreachable") : latency[host.id] === "wait" ? $t("hosts.measuring") : `${latency[host.id]} ms` }}</span>
                <span v-for="tag in host.tags" :key="tag" class="rounded-md bg-hover px-1.5 py-0.5 text-[10.5px] text-muted">{{ tag }}</span>
              </span>
            </button>
            <div class="actions z-10 flex">
              <button class="icon-btn" :title="$t('pro.diagnostics')" :aria-label="$t('pro.diagnostics')" @click="diagnose(host.id)"><Gauge :size="15" /></button>
              <button class="icon-btn" :title="$t('hosts.favorite')" :aria-label="$t('hosts.favorite')" :aria-pressed="host.favorite" @click="guard(data.toggleFavorite(host))"><Star :size="15" /></button>
              <button class="icon-btn" :title="$t('common.edit')" :aria-label="$t('common.edit')" @click="emit('edit', host)"><Pencil :size="15" /></button>
              <button class="icon-btn hover:text-danger!" :title="$t('common.delete')" :aria-label="$t('common.delete')" @click="doomed = host"><Trash2 :size="15" /></button>
            </div>
          </article>
        </div>
      </section>
    </div>

    <ProxyDialog v-model:open="proxyOpen" />
    <ImportDialog v-model:open="importOpen" />
    <AppDialog :open="!!doomed" :title="$t('host.deleteTitle', { name: doomed?.name })" :description="$t('host.deleteBody')" width="420px" @update:open="doomed = null">
      <template #footer>
        <button class="q-btn" @click="doomed = null">{{ $t("common.cancel") }}</button>
        <button class="q-btn border-transparent! bg-danger! text-white!" @click="confirmDelete">{{ $t("common.delete") }}</button>
      </template>
    </AppDialog>
  </div>
</template>

<style scoped>
.chip {
  display: inline-flex;
  height: 36px;
  align-items: center;
  gap: 7px;
  border-radius: 10px;
  padding-inline: 13px;
  color: var(--q-muted);
}
.chip b {
  font-weight: 500;
  opacity: 0.7;
}
.chip[aria-pressed="true"] {
  background: color-mix(in srgb, var(--q-accent) 14%, transparent);
  color: var(--q-accent);
}
.host-card {
  transition: transform 0.25s var(--ease-spring), border-color 0.2s;
}
.host-card:hover {
  transform: translateY(-2px);
  border-color: color-mix(in srgb, hsl(var(--hue) 70% 62%) 55%, transparent);
}
.host-card:has(button:focus-visible) {
  border-color: var(--q-accent);
}
.avatar {
  display: grid;
  width: 40px;
  height: 40px;
  flex-shrink: 0;
  place-items: center;
  border-radius: 12px;
  background: hsl(var(--hue) 70% 60% / 0.16);
  color: hsl(var(--hue) 70% 62%);
}
@media (hover: hover) {
  .actions {
    position: absolute;
    top: 10px;
    right: 10px;
    border-radius: 10px;
    background: var(--q-raised);
    opacity: 0;
    transition: opacity 0.15s;
  }
  .host-card:hover .actions,
  .actions:focus-within {
    opacity: 1;
  }
}
</style>
