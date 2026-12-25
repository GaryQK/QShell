import { cpuPercent, memoryUsed, type Stats } from "./docker";

export interface Point {
  at: number;
  cpu: number | null;
  memory: number | null;
  rx: number | null;
  tx: number | null;
  read: number | null;
  write: number | null;
}
export interface History {
  points: Point[];
  current: Point;
  previous: Stats;
}

type Counters = Map<string, number | undefined>;
function network(stats: Stats, field: "rx_bytes" | "tx_bytes"): Counters {
  return new Map(Object.entries(stats.networks ?? {}).map(([name, nic]) => [name, nic?.[field]]));
}
function disk(stats: Stats, op: "read" | "write"): Counters {
  const devices: Counters = new Map();
  // Do not add the Total/Sync/Async rows a second time.
  for (const row of stats.blkio_stats?.io_service_bytes_recursive ?? []) {
    if (row.op?.toLowerCase() === op) devices.set(`${row.major}:${row.minor}`, row.value);
  }
  return devices;
}

// Changes in membership and per-device counter resets must not turn into spikes.
function rate(before: Counters, now: Counters, seconds: number): number | null {
  if (!now.size || now.size !== before.size) return null;
  let sum = 0;
  for (const [key, value] of now) {
    const base = before.get(key);
    if (value == null || base == null || base < 0 || value < base) return null;
    sum += value - base;
  }
  return Number.isFinite(sum) ? sum / seconds : null;
}

/** Keep one counter snapshot per container, not 60 full engine responses. */
export function sample(stats: Stats, last?: History, received = Date.now()): History {
  const stamp = Date.parse(stats.read ?? "");
  const at = stamp > 0 ? stamp : received;
  const elapsed = last ? (at - last.current.at) / 1000 : 0;
  // Do not interpolate through an inactive tab or an engine clock reset.
  const prior = elapsed > 0 && elapsed <= 30 ? last : undefined;
  const prev = prior?.previous;
  const current: Point = {
    at, cpu: cpuPercent(stats), memory: memoryUsed(stats),
    rx: prev ? rate(network(prev, "rx_bytes"), network(stats, "rx_bytes"), elapsed) : null,
    tx: prev ? rate(network(prev, "tx_bytes"), network(stats, "tx_bytes"), elapsed) : null,
    read: prev ? rate(disk(prev, "read"), disk(stats, "read"), elapsed) : null,
    write: prev ? rate(disk(prev, "write"), disk(stats, "write"), elapsed) : null,
  };
  return { previous: stats, current, points: [...(prior?.points.slice(-59) ?? []), current] };
}

/**
 * One-shot readings return at once but lack the earlier CPU counters that the
 * percentage needs, so take those from the reading before.
 */
export function complete(stats: Stats, last?: History): Stats {
  return stats.precpu_stats?.system_cpu_usage || !last ? stats : { ...stats, precpu_stats: last.previous.cpu_stats };
}
