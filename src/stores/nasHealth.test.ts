// @vitest-environment happy-dom
import { createPinia, setActivePinia } from "pinia";
import { beforeEach, expect, it } from "vitest";
import { type Drive, type Host, type NasStorage } from "@/lib/api";
import { useDataStore } from "./data";
import { useNasHealthStore } from "./nasHealth";

beforeEach(() => {
  setActivePinia(createPinia());
  const data = useDataStore();
  data.vault = { mode: "password", unlocked: true };
  data.hosts = ["a", "b", "quick:test"].map(id => ({ id, name: id, address: id + ".lan" }) as Host);
});
function storage(state: NasStorage["arrays"][number]["state"], percent = 50): NasStorage {
  return { model: "NAS", version: "", build: "", raidReadable: true,
    volumes: [{ mount: "/volume1", used: percent, total: 100, free: 100 - percent, percent }],
    arrays: [{ name: "md2", level: "raid5", state, members: "", operation: "resync", progress: 20 }] };
}
const drive: Drive = { name: "sda", health: "passed", model: "HDD", bytes: 1024, temperature: 40, hours: 32,
  pending: 0, reallocated: null, uncorrectable: null, warning: null, mediaErrors: null };
const scan = (changes: Partial<Drive> = {}) => ({ available: true, truncated: false, drives: [{ ...drive, ...changes }] });

it("separates volume pressure from RAID, does not recover on missing or ambiguous members", () => {
  const m = useNasHealthStore(), a = m.capture("a")!;
  m.storage(a, storage("degraded", 95));
  expect(m.unread).toBe(2);
  m.alarms.forEach(row => row.acknowledged = true);
  m.storage(a, storage("degraded", 98));
  expect(m.unread).toBe(0);
  m.storage(a);
  expect(m.alarms.every(row => row.missing)).toBe(true);
  m.storage(a, { ...storage("online"), raidReadable: false, volumes: [] });
  expect(m.events).toHaveLength(2);
  m.storage(a, storage("active", 94));
  expect(m.alarms).toMatchObject([{ source: "raid", missing: true }]);
  m.storage(a, storage("inactive"));
  expect(m.unread).toBe(1);
  m.storage(a, storage("online"));
  expect(m.alarms).toHaveLength(0);
  expect(m.events.filter(e => !e.raised)).toHaveLength(2);
});
it("requires fresh SMART evidence and a real temperature, and reopens an escalated warning", () => {
  const m = useNasHealthStore(), a = m.capture("a")!;
  m.drives(a, scan({ health: "warning", pending: 3, temperature: 55 }));
  m.alarms.forEach(row => row.acknowledged = true);
  for (const health of ["denied", "timeout", "standby", "unknown"] as const) m.drives(a, scan({ health }));
  m.drives(a, { available: true, truncated: true, drives: [] });
  m.setLimit(a, 65);
  expect(m.alarms.every(row => row.missing)).toBe(true);
  expect(m.events).toHaveLength(2);
  m.drives(a, scan({ health: "failed", pending: 5, temperature: null }));
  expect(m.unread).toBe(1);
  expect(a.tracks.get("sda")?.increases.pending).toBe(2);
  m.drives(a, scan({ pending: null, temperature: null }));
  expect(m.alarms).toHaveLength(2);
  expect(a.tracks.get("sda")?.temperatures).toEqual([55]);
  m.drives(a, scan());
  expect(m.alarms).toHaveLength(0);
});
it("bounds manual readings and events, distinguishes limit changes and disk replacements from recovery", () => {
  const m = useNasHealthStore(), a = m.capture("a")!;
  for (let i = 0; i < 62; i++) m.drives(a, scan({ temperature: 55 }));
  expect(m.events).toHaveLength(1);
  expect(a.tracks.get("sda")?.temperatures).toHaveLength(60);
  for (let i = 0; i < 55; i++) { m.setLimit(a, 60); m.setLimit(a, 55); }
  expect(m.events).toHaveLength(100);
  expect(m.events.every(e => e.adjusted)).toBe(true);
  m.drives(a, scan({ model: "new disk" }));
  expect(m.alarms).toHaveLength(0);
  expect(m.events[0].adjusted).toBe(true);
  expect(a.tracks.get("sda")?.temperatures).toEqual([40]);
  m.drives(a, scan({ model: "new disk", hours: 1, temperature: 45 }));
  expect(a.tracks.get("sda")?.temperatures).toEqual([45]);
});
it("isolates hosts, rejects quick connections and expires outstanding replies across edits and locks", () => {
  const data = useDataStore(), m = useNasHealthStore();
  expect(m.capture("quick:test")).toBeUndefined();
  const a = m.capture("a")!, b = m.capture("b")!;
  m.drives(a, scan({ health: "failed" }));
  m.storage(b, storage("inactive"));
  data.hosts[0].address = "changed";
  m.storage(a, storage("degraded"));
  expect(a.tracks.size).toBe(0);
  expect(m.events).toMatchObject([{ host: "b" }]);
  data.hosts.pop(); data.hosts.pop();
  expect(m.events).toHaveLength(0);
  const next = m.capture("a")!;
  m.storage(next, storage("degraded"));
  data.vault!.unlocked = false;
  expect(m.capture("a")).toBeUndefined();
  data.vault!.unlocked = true;
  m.storage(next, storage("degraded"));
  expect(m.alarms.length + m.events.length).toBe(0);
});
