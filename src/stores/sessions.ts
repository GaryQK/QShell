import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { api, type Host } from "@/lib/api";

export type SessionStatus = "connecting" | "open" | "closed" | "failed";
export const MAX_PANES = 4;

export interface Session {
  /** Each connection attempt gets its own terminal id in the backend. */
  id: string;
  target: string;
  title: string;
  status: SessionStatus;
  /** Set on panes that share the tab of another session. */
  tab?: string;
  /** Folder to enter once the shell is ready. */
  startDir?: string;
  /** Opens a shell in this container instead of on the server. */
  container?: string;
  filesOpen?: boolean;
  filePath?: string;
  cwd?: string;
  mapping?: { shell: string; files: string; follow: boolean };
  directoryCommand?: string;
  quickHost?: Pick<Host, "username" | "address" | "port">;
}

export const useSessionStore = defineStore("sessions", () => {
  const items = ref<Session[]>([]);
  /** The visible tab; `null` shows the host library. */
  const tabId = ref<string | null>(null);
  const focused = ref<Record<string, string>>({});
  /** Tabs whose panes all receive what is typed in one of them. */
  const broadcast = ref<string[]>([]);
  const input = ref<{ id: string; text: string } | null>(null);

  const tabs = computed(() => items.value.filter((s) => !s.tab));
  const panes = (tab: string) => items.value.filter((s) => s.id === tab || s.tab === tab);
  const tabOf = (s: Session) => s.tab ?? s.id;
  /** The pane that has, or last had, the keyboard focus. */
  const activeId = computed(() => (tabId.value ? (focused.value[tabId.value] ?? tabId.value) : null));
  const active = computed(() => items.value.find((s) => s.id === activeId.value));
  const openCount = computed(() => items.value.filter((s) => s.status === "open").length);

  function open(target: string, title: string, options: Pick<Session, "startDir" | "container" | "tab"> = {}) {
    const id = crypto.randomUUID();
    items.value.push({ id, target, title, status: "connecting", ...options });
    tabId.value = options.tab ?? id;
    focused.value[tabId.value] = id;
  }

  async function quick(address: string, password?: string) {
    const { id, label, username, address: host, port } = await api.quickConnect(address, password || undefined);
    open(id, label);
    active.value!.quickHost = { username, address: host, port };
  }

  function reorder(id:string, before:string) {
    if (id === before) return;
    const ordered = tabs.value.map(t=>t.id);
    if (!ordered.includes(id) || !ordered.includes(before)) return;
    const destination = ordered.indexOf(before);
    ordered.splice(ordered.indexOf(id),1);
    ordered.splice(destination,0,id);
    items.value = ordered.flatMap(panes);
  }

  function duplicate() {
    const current = active.value;
    if (current) {
      open(current.target, current.title, { container: current.container });
      active.value!.quickHost = current.quickHost;
    }
  }

  // Keep the preference on the focused pane. Container shells must not show
  // the host filesystem as if it belonged to the container.
  const filesOpen = computed(() => !!active.value && !active.value.container &&
    (active.value.filesOpen ?? window.innerWidth >= 768));

  function toggleFiles() {
    const current = active.value;
    if (current && !current.container) current.filesOpen = !filesOpen.value;
  }

  function split() {
    const current = items.value.find((s) => s.id === activeId.value);
    if (!current || panes(tabOf(current)).length >= MAX_PANES) return;
    open(current.target, current.title, { tab: tabOf(current), container: current.container });
    active.value!.quickHost = current.quickHost;
  }

  function close(id: string) {
    const session = items.value.find((s) => s.id === id);
    if (!session) return;
    const tab = tabOf(session);
    const siblings = panes(tab).filter((s) => s.id !== id);
    const order = tabs.value.findIndex((s) => s.id === tab);
    items.value = items.value.filter((s) => s.id !== id);
    delete focused.value[tab];
    if (!siblings.length) {
      broadcast.value = broadcast.value.filter((t) => t !== tab);
      if (tabId.value === tab) tabId.value = (tabs.value[order] ?? tabs.value[order - 1])?.id ?? null;
      return;
    }
    if (session.tab) return;
    // The pane that gave the tab its id is gone, so the next one takes over.
    const [heir, ...rest] = siblings;
    heir!.tab = undefined;
    for (const pane of rest) pane.tab = heir!.id;
    broadcast.value = broadcast.value.map((t) => (t === tab ? heir!.id : t));
    if (tabId.value === tab) tabId.value = heir!.id;
  }

  function closeTab(tab: string) {
    for (const pane of panes(tab).reverse()) close(pane.id);
  }

  function focus(session: Session) {
    focused.value[tabOf(session)] = session.id;
  }

  function cycle(step: number) {
    const ids = [null, ...tabs.value.map((s) => s.id)];
    tabId.value = ids[(ids.indexOf(tabId.value) + step + ids.length) % ids.length] ?? null;
  }

  function toggleBroadcast(tab: string) {
    broadcast.value = broadcast.value.includes(tab) ? broadcast.value.filter((t) => t !== tab) : [...broadcast.value, tab];
  }

  /** Hands text to a terminal as if it had been pasted. */
  function paste(id: string, text: string) {
    input.value = { id, text };
  }

  return {
    items, tabs, tabId, activeId, active, duplicate, filesOpen, toggleFiles, openCount, broadcast, input, panes, tabOf, open, quick, split, close, closeTab, focus, cycle,
    reorder, toggleBroadcast, paste, openHost: (h: Host) => open(h.id, h.name),
  };
});
