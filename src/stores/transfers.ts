import { listen } from "@tauri-apps/api/event";
import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { api, type OnConflict, type TransferUpdate } from "@/lib/api";
import { useToastStore } from "./toasts";

interface Request {
  target: string;
  upload: boolean;
  source: string;
  targetDir: string;
  /** Set when the source is a temporary copy to clean up afterwards. */
  staged?: string;
  /** Relative local paths must never be retried via the ordinary transfer API. */
  paneToken?: string;
}

export interface Transfer extends TransferUpdate {
  /** Bytes per second. */
  speed: number;
  request?: Request;
}

export const useTransferStore = defineStore("transfers", () => {
  const items = ref<Transfer[]>([]);
  const samples = new Map<string, { at: number; done: number }>();
  const requests = new Map<string, Request>();
  // Keep durable uploads out of the ordinary retry/overwrite flow.
  const durable = new Map<string, Request>();
  const finished = new Set<(request: Request) => void>();
  const active = computed(() => items.value.filter((t) => t.state === "queued" || t.state === "running" || t.state === "paused"));
  const conflict = computed(() => items.value.find((t) => t.error?.code === "exists" && t.request));

  // The final event can arrive before the IPC call resolves for small uploads.
  function finish(request: Request, state: TransferUpdate["state"]) {
    if (request.staged && (state === "done" || state === "cancelled")) void api.unstageUpload(request.staged);
    if (state === "done") finished.forEach((notify) => notify(request));
  }

  function update(event: TransferUpdate) {
    const now = performance.now();
    const old = items.value.find((t) => t.id === event.id);
    if (event.state === "queued" || event.checking || old?.checking) samples.delete(event.id);
    const sample = samples.get(event.id);
    let speed = sample ? old?.speed ?? 0 : 0;
    if (!sample) samples.set(event.id, { at: now, done: event.done });
    else if (now - sample.at > 900) {
      speed = (Math.max(0,event.done - sample.done) / (now - sample.at)) * 1000;
      samples.set(event.id, { at: now, done: event.done });
    }
    // Events can arrive before `start` learns the id, so look requests up late.
    const request = old?.request ?? requests.get(event.id);
    const next: Transfer = { ...event, speed, request };
    if (old) Object.assign(old, { error: undefined }, next);
    else items.value.unshift(next);
    if (request) finish(request, event.state);
    if (event.recoverable) finishDurable(event);
  }

  function finishDurable(event: TransferUpdate) {
    const job = durable.get(event.id);
    if (!job || !["done", "failed", "cancelled"].includes(event.state)) return;
    durable.delete(event.id);
    finish(job, event.state);
  }

  function trackUpload(id: string, target: string, source: string, targetDir: string) {
    durable.set(id, { target, source, targetDir, upload: true });
    const item = items.value.find(t => t.id === id);
    if (item?.state === "done") finishDurable(item);
  }

  void listen<TransferUpdate>("transfer:update", (event) => update(event.payload));

  async function start(request: Request, onConflict: OnConflict = "ask") {
    try {
      const { target, upload, source, targetDir, paneToken } = request;
      const args = { target, upload, source, targetDir, onConflict };
      const id = paneToken !== undefined
        ? await api.paneTransfer({ ...args, token: paneToken })
        : await api.startTransfer(args);
      requests.set(id, request);
      const item = items.value.find((t) => t.id === id);
      if (item) {
        item.request = request;
        finish(request, item.state);
      }
    } catch (error) {
      if (request.staged) void api.unstageUpload(request.staged);
      useToastStore().error(error);
    }
  }

  /** Answers a name conflict; `null` skips the item. */
  function resolve(id: string, onConflict: OnConflict | null) {
    const item = items.value.find((t) => t.id === id);
    remove(id);
    if (item?.request && onConflict) void start(item.request, onConflict);
    else if (item?.request?.staged) void api.unstageUpload(item.request.staged);
  }

  function remove(id: string) {
    items.value = items.value.filter((t) => t.id !== id);
    samples.delete(id);
    requests.delete(id);
    durable.delete(id);
  }

  async function retry(item:Transfer) {
    if (item.state !== "failed" || !item.request) return;
    const request = item.request;
    try {
      await api.closeFiles(request.target);
    } catch (error) {
      useToastStore().error(error);
      return;
    }
    if (!requests.has(item.id)) return;
    remove(item.id);
    await start(request);
  }

  function clear() {
    for (const t of [...items.value]) if (!active.value.includes(t) && t.error?.code !== "exists") {
      if (t.request?.staged && t.state === "failed") void api.unstageUpload(t.request.staged);
      remove(t.id);
    }
  }

  function onFinished(callback: (request: Request) => void) {
    finished.add(callback);
    return () => finished.delete(callback);
  }

  return { items, active, conflict, start, trackUpload, retry, resolve, clear, onFinished };
});
