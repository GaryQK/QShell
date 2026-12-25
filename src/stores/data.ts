import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { api, type Host, type HostInput, type Proxy, type Snippet, type VaultStatus } from "@/lib/api";
import { errorText } from "./toasts";

export const useDataStore = defineStore("data", () => {
  const vault = ref<VaultStatus | null>(null);
  const vaultError = ref("");
  const hosts = ref<Host[]>([]);
  const proxies = ref<Proxy[]>([]);
  const snippets = ref<Snippet[]>([]);
  /** Counts local changes, so that sync knows when to run. */
  const edits = ref(0);
  const defaultProxy = ref<string | null>(null);
  const groups = computed(() => [...new Set(hosts.value.map((h) => h.group).filter(Boolean))].sort());

  async function start() {
    vaultError.value = "";
    try {
      await applyVault(await api.vaultInitialize());
    } catch (error) {
      vaultError.value = errorText(error);
    }
  }

  async function applyVault(status: VaultStatus) {
    vault.value = status;
    if (status.unlocked) await refresh();
  }

  async function refresh() {
    [hosts.value, proxies.value, defaultProxy.value, snippets.value] = await Promise.all([
      api.hosts(),
      api.proxies(),
      api.defaultProxy(),
      api.snippets(),
    ]);
  }

  async function saveHost(input: HostInput) {
    const host = await api.saveHost(input);
    edits.value++;
    await refresh();
    return host;
  }

  async function toggleFavorite(host: Host) {
    await api.setFavorite(host.id, !host.favorite);
    edits.value++;
    await refresh();
  }

  async function deleteHost(id: string) {
    await api.deleteHost(id);
    edits.value++;
    await refresh();
  }

  return {
    vault, vaultError, hosts, proxies, defaultProxy, snippets, edits, groups,
    start, applyVault, refresh, saveHost, toggleFavorite, deleteHost,
  };
});

export function matchesHost(host: Host, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const text = [host.name, host.address, host.username, host.group, ...host.tags].join(" ").toLowerCase();
  return words.every((word) => text.includes(word));
}
