import type { MetricHistory, MetricPoint } from "@/lib/api";
import { formatBytes } from "@/lib/format";

type Metric = Exclude<keyof MetricPoint, "at" | "count">;

/** Keep the real time axis even when the first or last bucket is empty.
 * Each move-to starts a new segment; isolated readings still get a dot. */
export function series(history: MetricHistory, key: Metric) {
  const { start, end, points, step } = history;
  const percent = key === "cpu" || key === "memory";
  const values = points.flatMap(point => {
    const value = point[key];
    return value === null ? [] : [{ at: point.at, value }];
  });
  const peak = Math.max(...values.map(p => p.value));
  const max = Math.max(percent ? 100 : 1, peak);
  const format = (value: number) => percent ? value.toFixed(1) + "%"
    : key === "temperature" ? value.toFixed(1) + " °C" : formatBytes(value) + "/s";
  const dots = values.map(({ at, value }) => {
    const midpoint = (Math.max(start, at) + Math.min(end, at + step)) / 2;
    return {
      at, label: format(value),
      x: 3 + (midpoint - start) / (end - start) * 394,
      y: 85 - value / max * 80,
    };
  });
  const path = dots.map((dot, i) => {
    const connected = i && dot.at - dots[i - 1].at === step;
    return (connected ? "L" : "M") + dot.x + " " + dot.y;
  }).join(" ");
  return { dots, path, latest: dots.at(-1)?.label, peak: dots.length ? format(peak) : undefined };
}
