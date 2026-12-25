import { defineStore } from "pinia";
import { computed, reactive, ref, watch } from "vue";
import { savedTarget, type Drive, type DriveSnapshot, type NasStorage, type SavedTarget } from "@/lib/api";
import { i18n } from "@/i18n";
import { useDataStore } from "./data";
import { useToastStore } from "./toasts";

type Source = "volume" | "raid" | "smart" | "hot";
type Reading = { host: string; source: Source; device: string; value: string | number; at: number; limit?: number };
interface Alarm extends Reading { since: number; acknowledged: boolean; missing: boolean }
interface NasEvent extends Reading { raised: boolean; adjusted: boolean }
const counts = ["reallocated", "pending", "uncorrectable", "mediaErrors"] as const;
interface Track {
  last: Drive;
  temperatures: number[];
  increases: Partial<Record<typeof counts[number], number>>;
  current: boolean;
  at: number;
  // A previously nonzero attribute cannot be cleared by an omitted field.
  outstanding: (typeof counts[number] | "warning")[];
}
interface Session {
  target: SavedTarget;
  limit: number;
  tracks: Map<string, Track>;
  alarms: Map<string, Alarm>;
}
const diskSource = (source: Source) => source === "smart" || source === "hot";
const key = (source: Source, device: string) => source + ":" + device;

/** A snapshot is evidence at one instant, not a background subscription.
 * The session object doubles as a generation token for late SSH replies. */
export const useNasHealthStore = defineStore("nasHealth", () => {
  const data = useDataStore();
  const toasts = useToastStore();
  const sessions = reactive(new Map<string, Session>());
  const events = ref<NasEvent[]>([]);
  const alarms = computed(() => [...sessions.values()].flatMap(s => [...s.alarms.values()]));
  const unread = computed(() => alarms.value.filter(a => !a.acknowledged).length);
  const targets = computed(() => new Map(data.vault?.unlocked ? data.hosts.map(h => [h.id, savedTarget(h)]) : []));
  watch(targets, current => {
    for (const [id, session] of sessions) {
      if (JSON.stringify(current.get(id)) === JSON.stringify(session.target)) continue;
      sessions.delete(id);
      session.alarms.clear();
      session.tracks.clear();
      events.value = events.value.filter(e => e.host !== id);
    }
  }, { flush: "sync" });
  function capture(host: string) {
    const target = targets.value.get(host);
    if (!target || host.startsWith("quick:")) return;
    if (!sessions.has(host)) sessions.set(host, { target, limit: 55, tracks: new Map(), alarms: new Map() });
    return sessions.get(host)!;
  }
  function valid(s: Session) { return sessions.get(s.target.id) === s; }

  // Mark absent devices unverified before applying just the conclusive readings.
  function begin(s: Session, action: "storage" | "drives" | "limit") {
    const adjusted = action === "limit";
    if (!adjusted) {
      const disk = action === "drives";
      for (const a of s.alarms.values()) if (diskSource(a.source) === disk) a.missing = true;
      if (disk) for (const t of s.tracks.values()) t.current = false;
    }
    const now = Date.now();
    let notified = false;
    return (source: Source, device: string, value: Reading["value"], raised: boolean, limit?: number, at = now) => {
      const id = key(source, device);
      const previous = s.alarms.get(id);
      const row = { host: s.target.id, at, source, device, value, limit };
      const worse = previous && previous.value !== value && (value === "failed" || value === "inactive");
      if (raised && previous && !worse) {
        Object.assign(previous, row, { missing: false });
        return;
      }
      if (!raised && !previous) return;
      if (raised) {
        s.alarms.set(id, { ...row, since: now, missing: false, acknowledged: false });
        if (!notified && !adjusted) toasts.error(i18n.global.t("pro.alertNotice"));
        notified = true;
      } else s.alarms.delete(id);
      events.value.unshift({ ...row, at: now, raised, adjusted });
      events.value.length = Math.min(events.value.length, 100);
    };
  }
  function storage(s: Session, snapshot?: NasStorage) {
    if (!valid(s)) return;
    const read = begin(s, "storage");
    if (!snapshot) return;
    for (const v of snapshot.volumes) read("volume", v.mount, v.percent, v.percent >= 95, 95);
    if (!snapshot.raidReadable) return;
    for (const a of snapshot.arrays) {
      if (["degraded", "inactive", "online"].includes(a.state)) read("raid", a.name, a.state, a.state !== "online");
    }
  }
  function drives(s: Session, snapshot?: DriveSnapshot) {
    if (!valid(s)) return;
    const read = begin(s, "drives");
    if (!snapshot?.available) return;
    for (const d of snapshot.drives) {
      if (!["passed", "warning", "failed"].includes(d.health)) continue;
      const last = s.tracks.get(d.name);
      const prev = last?.last;
      // No serial numbers: a different model, capacity or backwards power-on
      // clock retires the old slot without claiming the old disk recovered.
      const changed = prev && ((prev.model && d.model && prev.model !== d.model) ||
        (prev.bytes && d.bytes && prev.bytes !== d.bytes) ||
        (prev.hours != null && d.hours != null && d.hours < prev.hours));
      if (changed) {
        s.alarms.delete(key("smart", d.name));
        s.alarms.delete(key("hot", d.name));
      }
      const increases: Track["increases"] = {};
      const comparable = prev && !changed && prev.model === d.model && prev.bytes === d.bytes;
      if (comparable) for (const k of counts) {
        const before = prev[k], after = d[k];
        if (before != null && after != null && after > before) increases[k] = after - before;
      }
      const temperatures = comparable ? last.temperatures.slice() : [];
      if (d.temperature != null) temperatures.push(d.temperature);
      const outstanding = ([...counts, "warning"] as const).filter(k =>
        d[k] == null ? !changed && last?.outstanding.includes(k) : d[k] > 0);
      s.tracks.set(d.name, { last: d, increases, outstanding, temperatures: temperatures.slice(-60), current: true, at: Date.now() });
      if (d.health !== "passed" || !outstanding.length) read("smart", d.name, d.health, d.health !== "passed");
      if (d.temperature != null) read("hot", d.name, d.temperature, d.temperature >= s.limit, s.limit);
    }
  }
  // Re-evaluate the latest measured temperature, never append a sample or
  // describe changing the local limit as a physical recovery.
  function setLimit(s: Session, limit: number) {
    if (!valid(s) || limit === s.limit || !Number.isFinite(limit) || limit < 40 || limit > 80) return;
    s.limit = limit;
    const read = begin(s, "limit");
    for (const [device, track] of s.tracks) {
      const value = track.last.temperature;
      if (!track.current || value == null) continue;
      read("hot", device, value, value >= limit, limit, track.at);
    }
  }
  return { capture, valid, storage, drives, setLimit, events, alarms, unread };
});
