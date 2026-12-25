// @vitest-environment happy-dom
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api, type TransferUpdate } from "@/lib/api";
import { useTransferStore } from "./transfers";

let deliver: (event: { payload: TransferUpdate }) => void;
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_name, callback) => { deliver = callback; }),
}));
const request = { target: "host", upload: true, source: "a", targetDir: "/", staged: "temp" };
function report(state: TransferUpdate["state"], id = "job") {
  deliver({ payload: { id, state, direction: "upload", name: "a", done: 1, total: 2 } });
}

beforeEach(() => {
  setActivePinia(createPinia());
  vi.spyOn(api, "unstageUpload").mockResolvedValue(undefined);
});
afterEach(() => vi.restoreAllMocks());

it("cleans a staged upload even when completion arrives before the transfer ID", async () => {
  const store = useTransferStore();
  const done = vi.fn();
  store.onFinished(done);
  vi.spyOn(api, "startTransfer").mockImplementation(async () => {
    report("done");
    return "job";
  });
  await store.start(request);
  expect(done).toHaveBeenCalledOnce();
  expect(api.unstageUpload).toHaveBeenCalledWith("temp");
  expect(store.active).toHaveLength(0);
});

it("refreshes durable uploads but never routes them to ordinary retry or overwrite", () => {
  const store = useTransferStore();
  const done = vi.fn();
  store.onFinished(done);
  const payload = { id: "id", name: "a", done: 2, total: 2, direction: "upload" as const, recoverable: true };
  deliver({ payload: { ...payload, state: "done" } });
  store.trackUpload("id", "host", "a", "/dir");
  expect(done).toHaveBeenCalledWith({ target: "host", source: "a", targetDir: "/dir", upload: true });
  store.trackUpload("id2", "host", "a", "/dir");
  deliver({ payload: { ...payload, id: "id2", state: "failed", error: { code: "exists", message: "exists" } } });
  expect(store.conflict).toBeUndefined();
  expect(store.items[0]?.request).toBeUndefined();
  expect(done).toHaveBeenCalledOnce();
});

it("keeps paused jobs active and preserves the source until a retry succeeds", async () => {
  const store = useTransferStore();
  vi.spyOn(api, "startTransfer").mockResolvedValueOnce("job").mockResolvedValueOnce("retry");
  vi.spyOn(api, "closeFiles").mockResolvedValue(undefined);
  await store.start(request);
  report("paused");
  store.clear();
  expect(store.active).toHaveLength(1);
  report("failed");
  await store.retry(store.items[0]!);
  expect(api.closeFiles).toHaveBeenCalledWith("host");
  expect(api.unstageUpload).not.toHaveBeenCalled();
  report("done", "retry");
  expect(api.unstageUpload).toHaveBeenCalledOnce();
});

it("keeps the local grant through conflict resolution and never falls back to an unscoped path", async () => {
  const store = useTransferStore();
  const ordinary = vi.spyOn(api, "startTransfer");
  const pane = vi.spyOn(api, "paneTransfer").mockResolvedValueOnce("job").mockResolvedValueOnce("renamed");
  const args = { target: "nas", source: "docs/file", upload: true, targetDir: "/share" };
  await store.start({ ...args, paneToken: "grant" });
  deliver({ payload: { id: "job", state: "failed", direction: "upload", name: "file", done: 0, total: 0, error: { code: "exists", message: "exists" } } });
  store.resolve(store.conflict!.id, "rename");
  expect(pane).toHaveBeenLastCalledWith({ ...args, token: "grant", onConflict: "rename" });
  expect(ordinary).not.toHaveBeenCalled();
});
