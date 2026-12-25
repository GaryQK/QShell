import { expect, it, describe } from "vitest";
import { complete, sample } from "./containerStats";
import type { Stats } from "./docker";

function stats(n: number): Stats {
  return {
    read: new Date(1700000000000 + n * 2500).toISOString(),
    networks: { eth0: { rx_bytes: n * 1000, tx_bytes: n * 100 }, eth1: { rx_bytes: n * 500, tx_bytes: n * 50 } },
    blkio_stats: { io_service_bytes_recursive: [
      { major: 8, minor: 0, op: "Read", value: n * 1000 },
      { major: 8, minor: 1, op: "read", value: n * 250 },
      { major: 8, minor: 0, op: "Write", value: n * 750 },
      { major: 8, minor: 0, op: "Total", value: n * 2000 },
    ] },
  };
}
it("uses Engine timestamps and per-device deltas without counting totals", () => {
  const first = sample(stats(1));
  expect(first.current).toMatchObject({ cpu: null, memory: null, rx: null, write: null });
  expect(sample(stats(2), first).current).toMatchObject({ rx: 600, tx: 60, read: 500, write: 300 });
});
it("does not report missing counters, resets or changed interfaces as traffic", () => {
  const first = sample(stats(1));
  const next = stats(2);
  next.networks!.eth1!.rx_bytes = 0;
  next.blkio_stats!.io_service_bytes_recursive = null;
  expect(sample(next, first).current).toMatchObject({ rx: null, tx: 60, read: null, write: null });
  delete next.networks!.eth1;
  expect(sample(next, first).current.tx).toBeNull();
});
it("bounds the time series and invalidates baselines after a long gap or clock change", () => {
  let history = sample(stats(1));
  for (let i=2; i<=80; i++) history = sample(stats(i), history);
  expect(history.points).toHaveLength(60);
  expect(sample(stats(100), history).points).toHaveLength(1);
  expect(sample(stats(79), history).current.read).toBeNull();
});

describe("one-shot readings", () => {
  const cpu = (total: number, system: number) => ({ cpu_usage: { total_usage: total }, system_cpu_usage: system, online_cpus: 2 });

  it("takes the earlier counters from the reading before", () => {
    const first = sample({ read: "2026-01-01T00:00:00Z", cpu_stats: cpu(200, 2000), precpu_stats: cpu(100, 1000) });
    const next = complete({ read: "2026-01-01T00:00:05Z", cpu_stats: cpu(700, 3000), precpu_stats: { cpu_usage: { total_usage: 0 } } }, first);
    expect(sample(next, first).current.cpu).toBe(100);
  });

  it("leaves complete readings alone", () => {
    const stats = { cpu_stats: cpu(200, 2000), precpu_stats: cpu(100, 1000) };
    expect(complete(stats, sample(stats))).toBe(stats);
  });
});
