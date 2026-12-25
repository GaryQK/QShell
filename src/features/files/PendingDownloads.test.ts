// @vitest-environment happy-dom
import { createPinia, setActivePinia } from "pinia";
import { createApp, nextTick, type App } from "vue";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { i18n } from "@/i18n";
import { api } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import PendingDownloads from "./PendingDownloads.vue";

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const job = { upload: false, id: "job", target: "nas", source: "/remote.bin", destination: "/dir/local.bin",
  part: "/dir/.job.qshell-part", done: 1024, total: 2048, available: true };
let app: App;
const button = (root: string, key: string) => Array.from(document.querySelectorAll<HTMLButtonElement>(root + " button"))
  .find(b => b.textContent?.trim() === i18n.global.t(key));

beforeEach(() => {
  const pinia = createPinia();
  setActivePinia(pinia);
  useDataStore().vault = { mode: "password", unlocked: true };
  vi.spyOn(api, "pendingDownloads").mockResolvedValue([job]);
  vi.spyOn(api, "continueDownload").mockResolvedValue(job.id);
  vi.spyOn(api, "discardDownload").mockResolvedValue(undefined);
  app = createApp(PendingDownloads);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
});
afterEach(() => {
  app.unmount();
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

it("lists locally, conceals paths on lock, and resumes only on explicit confirmation", async () => {
  expect(api.pendingDownloads).not.toHaveBeenCalled();
  useUiStore().view = "files";
  await vi.waitFor(() => expect(document.body.textContent).toContain(job.source));
  button("main", "pro.resume")!.click();
  await vi.waitFor(() => expect(button("footer", "pro.resume")).toBeDefined());
  expect(api.continueDownload).not.toHaveBeenCalled();
  useDataStore().vault!.unlocked = false;
  await nextTick();
  expect(document.body.textContent).not.toContain(job.source);
  useDataStore().vault!.unlocked = true;
  await vi.waitFor(() => expect(button("main", "pro.resume")).toBeDefined());
  expect(button("footer", "pro.resume")).toBeUndefined();
  button("main", "pro.resume")!.click();
  await vi.waitFor(() => expect(button("footer", "pro.resume")).toBeDefined());
  button("footer", "pro.resume")!.click();
  expect(api.continueDownload).toHaveBeenCalledWith(job.id);
  expect(api.continueDownload).toHaveBeenCalledOnce();
});

it("resumes uploads only on confirmation", async () => {
  vi.mocked(api.pendingDownloads).mockResolvedValue([{ ...job, upload: true }]);
  const resume = vi.spyOn(api, "continueUpload").mockResolvedValue(job.id);
  useUiStore().view = "files";
  await vi.waitFor(() => expect(button("main", "pro.resume")).toBeDefined());
  button("main", "pro.resume")!.click();
  await vi.waitFor(() => expect(button("footer", "pro.resume")).toBeDefined());
  expect(resume).not.toHaveBeenCalled();
  button("footer", "pro.resume")!.click();
  expect(resume).toHaveBeenCalledWith(job.id);
  expect(api.continueDownload).not.toHaveBeenCalled();
});

it("forgets uploads without deleting remote data", async () => {
  vi.mocked(api.pendingDownloads).mockResolvedValue([{ ...job, upload: true }]);
  const forget = vi.spyOn(api, "forgetUpload").mockResolvedValue(undefined);
  useUiStore().view = "files";
  await vi.waitFor(() => expect(button("main", "pro.resume")?.disabled).toBe(false));
  document.querySelector<HTMLButtonElement>("main button[aria-label]")!.click();
  await vi.waitFor(() => expect(button("footer", "pro.forgetDownload")).toBeDefined());
  expect(document.body.textContent).toContain(job.part);
  expect(document.querySelector('input[type="checkbox"]')).toBeNull();
  button("footer", "pro.forgetDownload")!.click();
  expect(forget).toHaveBeenCalledWith(job.id);
  expect(api.discardDownload).not.toHaveBeenCalled();
  expect(api.continueDownload).not.toHaveBeenCalled();
});

it("disables recovery for a changed host and defaults to keeping the partial file", async () => {
  vi.mocked(api.pendingDownloads).mockResolvedValue([{ ...job, available: false }]);
  useUiStore().view = "files";
  await vi.waitFor(() => expect(button("main", "pro.resume")?.disabled).toBe(true));
  document.querySelector<HTMLButtonElement>("main button[aria-label]")!.click();
  await vi.waitFor(() => expect(button("footer", "pro.forgetDownload")).toBeDefined());
  expect(document.body.textContent).toContain(job.part);
  button("footer", "pro.forgetDownload")!.click();
  expect(api.discardDownload).toHaveBeenCalledWith(job.id, false);
  expect(api.continueDownload).not.toHaveBeenCalled();
});
