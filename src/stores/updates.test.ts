// @vitest-environment happy-dom
import { createPinia, setActivePinia } from "pinia";
import { nextTick } from "vue";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "@/lib/api";
import { useDataStore } from "./data";
import { useSettingsStore } from "./settings";
import { useUiStore } from "./ui";
import { useUpdateStore } from "./updates";

const { onCloseRequested } = vi.hoisted(() => ({ onCloseRequested: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ onCloseRequested }) }));
const release = { version: "1.10.0", notes: "Signed release", installable: true };

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
  setActivePinia(createPinia());
  useDataStore().vault = { mode: "password", unlocked: true };
  onCloseRequested.mockResolvedValue(vi.fn());
  vi.spyOn(api, "saveSettings").mockResolvedValue(undefined);
  vi.spyOn(api, "checkUpdate").mockResolvedValue(release);
  vi.spyOn(api, "downloadUpdate").mockResolvedValue(undefined);
  vi.spyOn(api, "installUpdate").mockResolvedValue(undefined);
});
afterEach(() => {
  useUpdateStore().stop();
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.restoreAllMocks();
  onCloseRequested.mockReset();
});

it("downloads after unlock without restarting, then installs only on an opted-in close", async () => {
  const store = useUpdateStore();
  store.schedule();
  await vi.advanceTimersByTimeAsync(3000);
  expect(store.phase).toBe("ready");
  expect(api.downloadUpdate).toHaveBeenCalledOnce();
  expect(api.installUpdate).not.toHaveBeenCalled();
  expect(onCloseRequested).not.toHaveBeenCalled();
  store.installOnExit = true;
  await nextTick();
  expect(onCloseRequested).toHaveBeenCalledOnce();
  expect(localStorage.getItem("qshell.installOnExit")).toBe("true");
  await onCloseRequested.mock.calls[0][0]({ preventDefault: vi.fn() });
  expect(api.installUpdate).toHaveBeenCalledWith(release.version, true);
});

it("does not install over active jobs or unsaved edits when closing",async()=>{
  const store=useUpdateStore();
  const active=vi.spyOn(api,"activeJobs").mockResolvedValue(true);
  store.guardClose=true;
  store.installOnExit=true;
  await store.check(true);
  await nextTick();
  const close=onCloseRequested.mock.calls[0][0];
  const preventDefault=vi.fn();
  await close({preventDefault});
  expect(preventDefault).toHaveBeenCalledOnce();
  expect(store.confirmQuit).toBe(true);
  active.mockResolvedValue(false);
  useUiStore().dirtyEditors++;
  await close({preventDefault});
  expect(preventDefault).toHaveBeenCalledTimes(2);
  expect(api.installUpdate).not.toHaveBeenCalled();
});

it("limits checks to once per day, never overlaps them and respects disabling checks", async () => {
  const store = useUpdateStore();
  vi.mocked(api.checkUpdate).mockResolvedValue(null);
  store.schedule();
  await Promise.all([store.check(), store.check()]);
  expect(store.phase).toBe("latest");
  await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000 - 10);
  expect(api.checkUpdate).toHaveBeenCalledOnce();
  await vi.advanceTimersByTimeAsync(7000);
  expect(api.checkUpdate).toHaveBeenCalledTimes(2);
  useSettingsStore().values.autoCheckUpdates = false;
  await vi.advanceTimersByTimeAsync(25 * 60 * 60 * 1000);
  expect(api.checkUpdate).toHaveBeenCalledTimes(2);
});

it("keeps a manual update available on mobile and releases without a signed package", async () => {
  const store = useUpdateStore();
  vi.mocked(api.checkUpdate).mockResolvedValueOnce({ ...release, installable: false });
  await store.check(true);
  await store.download();
  useUiStore().info.mobile = true;
  await store.check(true);
  expect(store.phase).toBe("available");
  expect(api.downloadUpdate).not.toHaveBeenCalled();
});

it("rejects a bad signature and lets a verified retry wait for active sessions", async () => {
  const store = useUpdateStore();
  vi.mocked(api.downloadUpdate).mockRejectedValueOnce("signature");
  vi.mocked(api.installUpdate).mockRejectedValueOnce("active");
  await store.check();
  expect(api.downloadUpdate).not.toHaveBeenCalled();
  await store.download();
  await store.install();
  expect(store.error).toBe("signature");
  expect(api.installUpdate).not.toHaveBeenCalled();
  await store.download();
  await store.install();
  expect(api.installUpdate).toHaveBeenCalledWith(release.version, false);
  expect(store.phase).toBe("ready");
  expect(store.error).toBe("active");
});

it("distinguishes unavailable releases from up to date and honours download preferences", async () => {
  const store = useUpdateStore();
  vi.mocked(api.checkUpdate).mockRejectedValueOnce("unpublished");
  await store.check();
  expect(store.error).toBe("unpublished");
  expect(store.phase).toBe("idle");
  useSettingsStore().values.autoDownloadUpdates = false;
  await store.check(true);
  expect(store.phase).toBe("available");
  expect(store.error).toBe("");
  expect(api.downloadUpdate).not.toHaveBeenCalled();
});
