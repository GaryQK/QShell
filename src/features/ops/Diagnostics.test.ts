// @vitest-environment happy-dom
import { createApp, nextTick } from "vue";
import { expect, it, vi } from "vitest";
import { createPinia } from "pinia";
import { i18n } from "@/i18n";
import { api, type Host, type NasStorage } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import { useNasHealthStore } from "@/stores/nasHealth";
import Diagnostics from "./Diagnostics.vue";

it("renders volume pressure, missing RAID members and recovery as separate signals", async () => {
  vi.spyOn(api,"diagnose").mockResolvedValue({ checks: { shell: true, dsm: true }, sftp: "ok",
    nas: { model: "DS920+", version: "7.2", build: "1234",
      volumes: [{ mount: "/volume1", total: 100000, used: 96000, free: 4000, percent: 96 }],
      arrays: [{ name: "md2", level: "raid5", state: "degraded", members: "UU_", operation: "recovery", progress: 12.5 }] } });
  const app = createApp(Diagnostics, { target: "test" });
  app.use(createPinia()).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  try {
    await nextTick();
    await nextTick();
    expect(document.querySelector('[role="meter"]')?.getAttribute('aria-valuenow')).toBe('96');
    for (const value of ['DS920+', 'DSM 7.2-1234', '2/3', '12.5%', i18n.global.t('pro.raidState.degraded')]) {
      expect(document.body.textContent).toContain(value);
    }
  } finally { app.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); }
});

it("limits optional polling to visible storage and discards a late response on endpoint change", async () => {
  vi.useFakeTimers();
  const pinia = createPinia(), data = useDataStore(pinia), ui = useUiStore(pinia);
  data.hosts = [{ id: "test", name: "nas", address: "nas.lan" } as Host];
  data.vault = { mode: "password", unlocked: true };
  ui.view = "ops";
  const nas: NasStorage = { model: "NAS", version: "", build: "", raidReadable: true, volumes: [], arrays: [] };
  const diagnose = vi.spyOn(api,"diagnose").mockResolvedValue({ checks: { shell: true, dsm: true }, sftp: "ok", nas });
  const drives = vi.spyOn(api,"drives");
  const inventory = vi.spyOn(api,"inventory");
  let finish!: (value: NasStorage) => void;
  const storage = vi.spyOn(api,"nasStorage").mockResolvedValueOnce({ ...nas,
    arrays: [{ name: "md2", level: "raid5", state: "degraded", members: "UU_", operation: "", progress: null }] })
    .mockRejectedValueOnce(new Error("offline"))
    .mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  const app = createApp(Diagnostics, { target: "test" });
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  const health = useNasHealthStore(pinia);
  try {
    await vi.advanceTimersByTimeAsync(60_000);
    expect(storage).not.toHaveBeenCalled();
    document.querySelector<HTMLInputElement>('input[type="checkbox"]')!.click();
    await nextTick();
    ui.view = "files";
    await vi.advanceTimersByTimeAsync(60_000);
    expect(storage).not.toHaveBeenCalled();
    ui.view = "ops";
    await vi.advanceTimersByTimeAsync(60_000);
    expect(health.unread).toBe(1);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(health.alarms[0].missing).toBe(true);
    expect(document.body.textContent).toContain(i18n.global.t("pro.nasStale"));
    await vi.advanceTimersByTimeAsync(120_000);
    expect(storage).toHaveBeenCalledTimes(3);
    data.hosts[0].address = "other.lan";
    finish({ ...nas, model: "stale result" });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(document.body.textContent).not.toContain("stale result");
    expect(health.alarms).toHaveLength(0);
    expect(storage).toHaveBeenCalledTimes(3);
    expect(diagnose).toHaveBeenCalledOnce();
    expect(drives).not.toHaveBeenCalled();
    expect(inventory).not.toHaveBeenCalled();
  } finally { app.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); vi.useRealTimers(); }
});
