// @vitest-environment happy-dom
import { createPinia } from "pinia";
import { createApp, nextTick, type App } from "vue";
import { expect, it, vi, afterEach } from "vitest";
import { i18n } from "@/i18n";
import { api, type Drive, type Host } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useNasHealthStore } from "@/stores/nasHealth";
import { useUiStore } from "@/stores/ui";
import DriveHealth from "./DriveHealth.vue";

let app: App;
const { t } = i18n.global;
const button = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === t(key));
const drive: Drive = { name: "sata1", model: "HDD", bytes: 10240000, health: "denied", hours: null,
  temperature: null, reallocated: null, pending: null, uncorrectable: null, mediaErrors: null, warning: null };
function mount() {
  app = createApp(DriveHealth, { target: "nas" });
  app.use(createPinia()).use(i18n).mount(document.body.appendChild(document.createElement("main")));
}
afterEach(() => { app.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); });

it("never scans on mount or escalates a denied probe without a second user action", async () => {
  const read = vi.spyOn(api, "drives").mockResolvedValueOnce({ available: true, truncated: false, drives: [drive] })
    .mockResolvedValueOnce({ available: true, truncated: false, drives: [{ ...drive, health: "passed", temperature: 58, hours: 102 }] });
  mount();
  expect(read).not.toHaveBeenCalled();
  button("pro.driveRead")!.click();
  await vi.waitFor(() => expect(document.body.textContent).toContain(t("pro.driveState.denied")));
  expect(read.mock.calls).toEqual([["nas", false]]);
  button("pro.driveAdmin")!.click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("58 °C"));
  expect(read).toHaveBeenLastCalledWith("nas", true);
  expect(document.querySelector('[role="alert"]')).not.toBeNull();
  const threshold = document.querySelector("select")!;
  threshold.value = "65";
  threshold.dispatchEvent(new Event("change"));
  await nextTick();
  expect(document.querySelector('[role="alert"]')).toBeNull();
  expect(useUiStore().jobs).toBe(0);
  expect(read).toHaveBeenCalledTimes(2);
});
it("shows missing smartctl instead of a false pass", async () => {
  vi.spyOn(api, "drives").mockResolvedValue({ available: false, truncated: false, drives: [{ ...drive, health: "unknown" }] });
  mount();
  button("pro.driveRead")!.click();
  await vi.waitFor(() => expect(document.body.textContent).toContain(t("pro.driveMissing")));
  expect(document.body.textContent).not.toContain(t("pro.driveState.passed"));
  expect(button("pro.driveAdmin")).toBeUndefined();
});

it("displays manual temperature trends and changes the session limit without taking a new sample", async () => {
  const pinia = createPinia(), data = useDataStore(pinia);
  data.vault = { mode: "password", unlocked: true };
  data.hosts = [{ id: "nas", name: "NAS" } as Host];
  const health = useNasHealthStore(pinia);
  const read = vi.spyOn(api,"drives").mockResolvedValueOnce({ available: true, truncated: false,
    drives: [{ ...drive, health: "passed", temperature: 49, pending: 0 }] })
    .mockResolvedValueOnce({ available: true, truncated: false,
      drives: [{ ...drive, health: "warning", temperature: 58, pending: 3 }] });
  app = createApp(DriveHealth, { target: "nas" });
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  button("pro.driveRead")!.click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("49 °C"));
  button("pro.driveRead")!.click();
  await vi.waitFor(() => expect(document.body.textContent).toContain(t("pro.nasTrend", { n: 2 })));
  expect(document.body.textContent).toContain("↑ +3");
  expect(health.unread).toBe(2);
  const select = document.querySelector("select")!;
  select.value = "65";
  select.dispatchEvent(new Event("change")); await nextTick();
  expect(health.unread).toBe(1);
  expect(health.events[0].adjusted).toBe(true);
  expect(health.capture("nas")!.tracks.get("sata1")?.temperatures).toEqual([49, 58]);
  expect(read).toHaveBeenCalledTimes(2);
});
