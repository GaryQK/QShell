import { defineStore } from "pinia";
import { computed, onScopeDispose, reactive, ref, shallowReactive, watch } from "vue";
import { api, type Host, type Sample } from "@/lib/api";
import { defaults, evaluate, readings, validLimits, type Limits, type Reading, type Tracker } from "@/lib/alerts";
import { useDataStore } from "./data";
import { errorText, useToastStore } from "./toasts";
import { i18n } from "@/i18n";

const LIMITS_KEY = "qshell.alertLimits.v1";
export const MAX_HOSTS = 8;
const STALE_MS = 20_000;
const endpoint = (h: Host) => JSON.stringify([h.address,h.port,h.username,h.jumpHostId,h.proxy]);
function loadLimits(): Limits {
  try {
    const value = JSON.parse(localStorage.getItem(LIMITS_KEY) ?? "null");
    if (validLimits(value)) return value;
  } catch { /* Invalid or inaccessible device preferences. */ }
  return { ...defaults };
}
interface Feed {
  id: string;
  users: number;
  endpoint?: string;
  history: Sample[];
  at: number;
  stale: boolean;
  error: string;
  timer?: ReturnType<typeof setTimeout>;
}
interface Pin { states: Map<string, Tracker> }
interface AlertEvent extends Reading { host: string; at: number; raised: boolean; limit: number }

/** Live panels and the explicit watchlist borrow the same stream per target.
 * Nothing here restores SSH logins from preferences on application startup. */
export const useMonitorStore = defineStore("monitors", () => {
  const data = useDataStore();
  const feeds = shallowReactive(new Map<string, Feed>());
  const pins = reactive(new Map<string, Pin>());
  const limits = ref(loadLimits());
  const events = ref<AlertEvent[]>([]);
  const cards = computed(() => [...pins].map(([host,pin]) => {
    const feed = feeds.get(host)!;
    const sample = feed.history.at(-1);
    const alarms = [...pin.states.values()].flatMap(s => s.alarm ? [s.alarm] : []);
    return { host, feed, sample, alarms, stats: sample && readings(sample),
      name: data.hosts.find(h => h.id === host)?.name ?? host };
  }));
  const alarms = computed(() => cards.value.flatMap(c => c.alarms.map(alarm => ({ host: c.host, name: c.name, alarm }))));
  const unread = computed(() => alarms.value.filter(row => !row.alarm.acknowledged).length);
  const offline = computed(() => cards.value.filter(c => c.feed.error || c.feed.stale).length);

  // Only generic notices reach the global toast layer, never host names or paths.
  const toasts = useToastStore();
  watch(offline, (count, old) => {
    if (count > old) toasts.error(i18n.global.t("pro.missingMonitors"));
  });
  function inspect(host: string, sample: Sample | null) {
    const pin = pins.get(host);
    if (!pin) return;
    const now = Date.now();
    let notify = false;
    evaluate(pin.states, sample, limits.value, now, (reading, raised) => {
      notify ||= raised;
      events.value.unshift({ ...reading, host, raised, at: now, limit: limits.value[reading.metric] });
      if (events.value.length > 100) events.value.pop();
    });
    if (notify) toasts.error(i18n.global.t("pro.alertNotice"));
  }
  function stop(feed: Feed) {
    clearTimeout(feed.timer);
    const id = feed.id;
    feed.id = "";
    if (id) void api.stopMonitor(id).catch(() => {});
  }
  function start(host: string, feed: Feed) {
    stop(feed);
    const id = crypto.randomUUID();
    const saved = data.hosts.find(h => h.id === host);
    feed.endpoint = saved && endpoint(saved);
    feed.id = id;
    feed.history = [];
    feed.error = "";
    feed.stale = false;
    feed.at = 0;
    function ended(error: unknown) {
      if (feed.id !== id) return;
      clearTimeout(feed.timer);
      feed.id = "";
      feed.error = errorText(error);
      inspect(host, null);
    }
    void api.startMonitor(id, host, sample => {
      if (feed.id !== id || !data.vault?.unlocked) return;
      clearTimeout(feed.timer);
      const now = Date.now();
      if (feed.stale || (feed.at && now - feed.at >= STALE_MS)) {
        inspect(host, null);
        feed.history = [];
      }
      feed.at = now;
      feed.stale = false;
      feed.history = [...feed.history.slice(-59), sample];
      // Ignore the counter baseline when evaluating thresholds.
      if (feed.history.length > 1) inspect(host, sample);
      feed.timer = setTimeout(() => {
        if (feed.id === id) { feed.stale = true; inspect(host, null); }
      }, STALE_MS);
    }).then(() => ended(i18n.global.t("pro.monitorEnded")), ended);
  }
  function acquire(host: string) {
    if (!host || !data.vault?.unlocked) return;
    let feed = feeds.get(host);
    if (!feed) {
      feed = shallowReactive<Feed>({ users: 0, id: "", history: [], at: 0, stale: false, error: "" });
      feeds.set(host, feed);
      start(host, feed);
    }
    feed.users++;
  }
  function release(host: string) {
    const feed = feeds.get(host);
    if (!feed || --feed.users > 0) return;
    // Hand off between the terminal and Operations in one Vue render pass.
    queueMicrotask(() => {
      if (feeds.get(host) === feed && !feed.users) { stop(feed); feeds.delete(host); }
    });
  }
  function retry(host: string) {
    const feed = feeds.get(host);
    if (feed && (feed.error || feed.stale) && data.vault?.unlocked) start(host,feed);
  }
  function add(host: string) {
    const saved = data.hosts.find(h => h.id === host);
    if (!saved || host.startsWith("quick:") || !data.vault?.unlocked || pins.has(host) || pins.size >= MAX_HOSTS) return;
    acquire(host);
    pins.set(host, { states: new Map() });
  }
  function remove(host: string) {
    if (!pins.delete(host)) return;
    events.value = events.value.filter(e => e.host !== host);
    release(host);
  }
  function clearBoard() { for (const host of pins.keys()) remove(host); }
  function configure(value: Limits) {
    if (!validLimits(value)) return;
    localStorage.setItem(LIMITS_KEY, JSON.stringify(value));
    for (const pin of pins.values()) {
      for (const key of pin.states.keys()) {
        const metric = key.split(":")[0] as keyof Limits;
        if (limits.value[metric] !== value[metric]) pin.states.delete(key);
      }
    }
    limits.value = { ...value };
  }
  function reset() {
    pins.clear();
    events.value = [];
    for (const feed of feeds.values()) stop(feed);
    feeds.clear();
  }
  watch(() => data.vault?.unlocked, unlocked => { if (!unlocked) reset(); }, { flush: "sync" });
  watch(() => data.hosts, hosts => {
    // Drop obsolete readings even when a second panel still owns the feed.
    // An open terminal may legitimately retain a login to the old endpoint.
    for (const [host,feed] of feeds) {
      if (!feed.endpoint) continue;
      const current = hosts.find(h => h.id === host);
      if (current && endpoint(current) === feed.endpoint) continue;
      remove(host);
      stop(feed);
      feed.history = [];
      feed.at = 0;
      feed.stale = false;
      feed.error = i18n.global.t("errors.monitor_changed");
    }
  }, { deep: true });
  onScopeDispose(reset);
  return { feeds, cards, alarms, unread, offline, limits, events, acquire, release, retry, add, remove, clearBoard, configure };
});
