import { expect, it } from "vitest";
import { sample } from "./containerStats";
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
