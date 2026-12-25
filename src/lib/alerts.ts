import type { Sample } from "./api";

export const defaults = { cpu: 90, memory: 90, disk: 90, temperature: 85 };
export type Limits = typeof defaults;
export type Metric = keyof Limits;
export const metrics = Object.keys(defaults) as Metric[];
export const labels = { cpu: "metrics.cpu", memory: "metrics.memory", disk: "metrics.disks", temperature: "pro.temperature" };
export const maximum = (key: Metric) => key === "temperature" ? 150 : 100;
export const unit = (key: Metric) => key === "temperature" ? "°C" : "%";
export const validLimits = (settings: Limits) => settings && metrics.every(k =>
  Number.isInteger(settings[k]) && settings[k] >= 0 && settings[k] <= maximum(k));

export function readings(sample: Sample) {
  const memory = sample.memTotal > 0 ? 100 * sample.memUsed / sample.memTotal : null;
  const disks = sample.disks.filter(d => d.total > 0).map(d => ({ mount: d.mount, value: 100 * d.used / d.total }));
  return { memory, disks, fullest: disks.reduce<typeof disks[number] | undefined>((a,d) => !a || d.value > a.value ? d : a, undefined) };
}

export interface Reading { metric: Metric; value: number; mount: string }
export interface Alarm extends Reading { since: number; acknowledged: boolean; missing: boolean }
export interface Tracker { streak: number; alarm?: Alarm }
export type Transition = (reading: Reading, raised: boolean) => void;

/** A missing reading is neither zero nor a recovery. Each mount has its own
 * streak; a different volume filling up must not complete another's streak. */
export function evaluate(states: Map<string, Tracker>, sample: Sample | null, limits: Limits, now: number, emit: Transition) {
  const seen = new Set<string>();
  function check(metric: Metric, value: number | null | undefined, mount = "") {
    const limit = limits[metric];
    if (!limit || value == null || !Number.isFinite(value)) return;
    const id = metric + ":" + mount;
    if (seen.has(id)) return;
    seen.add(id);
    const state = states.get(id) ?? { streak: 0 };
    const reading = { metric, value, mount };
    const high = value >= limit;
    if (state.alarm) {
      state.alarm.value = value;
      state.alarm.missing = false;
      state.streak = high ? 0 : state.streak + 1;
      if (state.streak >= 3) {
        states.delete(id);
        emit(reading, false);
      }
    } else if (high) {
      if (++state.streak === 3) {
        state.streak = 0;
        state.alarm = { ...reading, since: now, acknowledged: false, missing: false };
        emit(reading, true);
      }
      states.set(id, state);
    } else states.delete(id);
  }
  if (sample) {
    const { memory, disks } = readings(sample);
    check("cpu", sample.cpu);
    check("memory", memory);
    check("temperature", sample.temperature);
    for (const d of disks) check("disk", d.value, d.mount);
  }
  for (const [id, state] of states) {
    if (seen.has(id)) continue;
    if (!state.alarm) states.delete(id);
    else { state.alarm.missing = true; state.streak = 0; }
  }
}
