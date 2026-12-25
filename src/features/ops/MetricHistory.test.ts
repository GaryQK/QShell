// @vitest-environment happy-dom
import { createPinia } from "pinia";
import { createApp, nextTick, type App } from "vue";
import { afterEach, expect, it, vi } from "vitest";
import { api, type Host, type MetricHistory } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import { i18n } from "@/i18n";
import { series } from "./history";
import OpsView from "./OpsView.vue";

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const sample = { count: 2, cpu: 11, memory: 20, rx: 0, tx: 1024, reading: null, writing: null, temperature: 48 };
const history: MetricHistory = {
  enabled: false, start: 0, end: 3600000, step: 60000,
  points: [0, 1, 3, 4, 5].map(n => ({ ...sample, at: n*60000, temperature: n === 4 ? null : 48 })),
};
it("preserves zeroes and real gaps, including missing readings and long windows", () => {
  const chart = series(history, "temperature");
  expect(chart.dots).toHaveLength(4);
  expect(chart.path.match(/[ML]/g)).toEqual(["M","L","M","M"]);
  expect(series(history, "reading").peak).toBeUndefined();
  expect(series(history, "rx").latest).toBe("0 B/s");
  const week = { ...history, step: 3600000, end: 168*3600000, points: Array.from({length:168}, (_,i) => ({...sample,at:i*3600000})) };
  expect(series(week,"cpu").dots.every(d => d.x > 0 && d.x < 400)).toBe(true);
});
let app: App | undefined;
afterEach(() => { app?.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); });
it("loads offline, requires a confirmation to clear and hides charts when locked", async () => {
  const pinia = createPinia();
  const data = useDataStore(pinia);
  data.vault = { mode: "password", unlocked: true };
  data.hosts = [{ id: "nas", name: "nas" } as Host];
  useUiStore(pinia).view = "ops";
  const read = vi.spyOn(api,"metricHistory").mockResolvedValue(history);
  const monitor = vi.spyOn(api,"startMonitor");
  const processes = vi.spyOn(api,"processes");
  const { t } = i18n.global;
  const button = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === t(key))!;
  app = createApp(OpsView);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  button("ops.history").click();
  await nextTick();
  const picker = document.querySelector("select")!;
  picker.value = "nas";
  picker.dispatchEvent(new Event("change"));
  await vi.waitFor(() => expect(document.querySelectorAll("circle title").length).toBeGreaterThan(0));
  expect(read).toHaveBeenCalledWith("nas",1,"read");
  button("pro.range168").click();
  await nextTick(); await nextTick();
  expect(read).toHaveBeenCalledWith("nas",168,"read");
  read.mockResolvedValue({ ...history, enabled: true });
  button("pro.recordHistory").click();
  await vi.waitFor(() => expect(button("pro.pauseHistory")).toBeDefined());
  expect(read).toHaveBeenCalledWith("nas",168,"enable");
  document.querySelector<HTMLButtonElement>('button[title="'+t('pro.historyClear')+'"]')!.click();
  await vi.waitFor(() => expect(button("pro.clear")).toBeDefined());
  expect(read).not.toHaveBeenCalledWith("nas",168,"clear");
  button("pro.clear").click();
  expect(read).toHaveBeenCalledWith("nas",168,"clear");
  expect(monitor).not.toHaveBeenCalled();
  expect(processes).not.toHaveBeenCalled();
  data.vault.unlocked = false;
  await nextTick();
  expect(document.querySelector("circle title")).toBeNull();
});
