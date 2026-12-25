// @vitest-environment happy-dom
import { createPinia, setActivePinia } from "pinia";
import { createApp, nextTick, type App } from "vue";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { i18n } from "@/i18n";
import { api, type Host, type Sample } from "@/lib/api";
import { defaults } from "@/lib/alerts";
import { useDataStore } from "./data";
import { useNasHealthStore } from "./nasHealth";
import { useUiStore } from "./ui";
import { useMonitorStore, MAX_HOSTS } from "./monitors";
import OpsView from "@/features/ops/OpsView.vue";

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const callbacks: ((s: Sample) => void)[] = [];
const good: Sample = {
  host: "NAS", kernel: "", os: "", uptime: 10, cpu: 45, cores: [45], load: [0,0,0], memUsed: 10, memTotal: 100,
  swapUsed: 0, swapTotal: 10, rx: 0, tx: 0, rxTotal: 0, txTotal: 0, temperature: 45, tcp: null, disks: [], top: [],
};
const samples = (n: number, changes: Partial<Sample> = {}, index = 0) => {
  for (let i = 0; i < n; i++) callbacks[index]({ ...good, ...changes });
};
let pinia: ReturnType<typeof createPinia>;
let app: App | undefined;
beforeEach(() => {
  localStorage.clear();
  pinia = createPinia();
  setActivePinia(pinia);
  const data = useDataStore();
  data.vault = { mode: "password", unlocked: true };
  data.hosts = Array.from({length: MAX_HOSTS + 1}, (_,i) => ({ id: "h"+i, name: "host"+i, address: "ip"+i } as Host));
  vi.spyOn(api,"startMonitor").mockImplementation((_id,_host,callback) => {
    callbacks.push(callback);
    return new Promise(() => {});
  });
  vi.spyOn(api,"stopMonitor").mockResolvedValue(undefined);
});
afterEach(() => {
  app?.unmount(); app = undefined;
  useMonitorStore(pinia).$dispose();
  callbacks.length = 0;
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.restoreAllMocks();
});
it("shares one stream across consumers and drops data arriving after the last release", async () => {
  const m = useMonitorStore();
  m.acquire("h0"); m.add("h0"); m.add("h0"); m.acquire("h0");
  m.add("quick:test"); m.add("absent");
  expect(api.startMonitor).toHaveBeenCalledOnce();
  samples(64);
  expect(m.cards[0].feed.history).toHaveLength(60);
  m.remove("h0"); m.release("h0"); await nextTick();
  expect(api.stopMonitor).not.toHaveBeenCalled();
  m.release("h0"); await nextTick();
  expect(api.stopMonitor).toHaveBeenCalledOnce();
  m.add("h0"); samples(5, { cpu: 99 });
  expect(m.cards[0].sample).toBeUndefined();
  expect(m.events).toHaveLength(0);
});
it("isolates hosts and mounts, debounces both transitions and never treats missing data as recovery", () => {
  const m = useMonitorStore(); m.add("h0"); m.add("h1");
  const hot = { cpu: 90, memUsed: 90, temperature: 85, disks: [{ mount: "/a", used: 90, total: 100 }] };
  samples(3,hot); // includes the baseline
  samples(3,good,1);
  expect(m.events).toHaveLength(0);
  samples(1,{...hot,disks:[{mount:"/b",used:91,total:100}]});
  expect(m.unread).toBe(3);
  samples(4,hot);
  expect(m.unread).toBe(4);
  expect(m.events).toHaveLength(4);
  m.alarms[0].alarm.acknowledged = true;
  expect(m.unread).toBe(3);
  samples(3,{ temperature:null });
  expect(m.alarms).toHaveLength(2);
  expect(m.alarms.every(a => a.alarm.missing && a.host === "h0")).toBe(true);
  samples(2,{disks:[{mount:"/a",used:12,total:100}]});
  expect(m.alarms).toHaveLength(2);
  samples(1,{disks:[{mount:"/a",used:12,total:100}]});
  expect(m.alarms).toHaveLength(0);
  expect(m.events.filter(e => !e.raised)).toHaveLength(4);
});
it("rejects invalid limits, resets only changed rules and caps the event list", () => {
  const m = useMonitorStore(); m.add("h0");
  samples(5,{cpu:99,temperature: 90});
  m.configure({...defaults, cpu:101});
  expect(m.limits.cpu).toBe(90);
  m.configure({...defaults, cpu:0});
  expect(m.alarms.map(a => a.alarm.metric)).toEqual(["temperature"]);
  for (let i=0;i<55;i++) { samples(3); samples(3,{ cpu:99, temperature:90 }); }
  expect(m.events).toHaveLength(100);
  expect(m.events.every(e => e.metric === "temperature")).toBe(true);
  expect(localStorage.getItem("qshell.alertLimits.v1")).not.toContain("h0");
});
it("marks silent streams stale, restarts manually and ignores the old channel", async () => {
  vi.useFakeTimers();
  const m = useMonitorStore(); m.add("h0");
  samples(4,{cpu:99});
  vi.advanceTimersByTime(20_001);
  expect(m.offline).toBe(1);
  expect(m.alarms[0].alarm.missing).toBe(true);
  m.retry("h0"); samples(4);
  expect(m.cards[0].sample).toBeUndefined();
  samples(4, good, 1);
  expect(m.offline).toBe(0);
  expect(m.alarms).toHaveLength(0);
  expect(api.stopMonitor).toHaveBeenCalledOnce();
});
it("invalidates old readings when a live detail panel remains open during an edit", async () => {
  const m = useMonitorStore(); m.acquire("h0"); m.add("h0");
  samples(5,{cpu:98});
  useDataStore().hosts[0].address = "changed";
  await nextTick();
  expect(m.cards).toHaveLength(0);
  expect(m.feeds.get("h0")?.error).toBe(i18n.global.t("errors.monitor_changed"));
  samples(4);
  expect(m.feeds.get("h0")?.history).toHaveLength(0);
  expect(api.stopMonitor).toHaveBeenCalledOnce();
});
it("bounds the watchlist and stops on endpoint change, deletion and vault lock without auto-restarting", async () => {
  const m = useMonitorStore(); const data = useDataStore();
  data.hosts.forEach(h => m.add(h.id));
  expect(m.cards).toHaveLength(MAX_HOSTS);
  data.hosts[0].port = 2222; data.hosts.splice(1,1);
  await nextTick(); await nextTick();
  expect(m.cards).toHaveLength(MAX_HOSTS-2);
  samples(4,{cpu:96},2);
  expect(m.unread).toBe(1);
  data.vault!.unlocked = false;
  expect(m.events.length + m.cards.length + m.feeds.size).toBe(0);
  expect(api.stopMonitor).toHaveBeenCalledTimes(MAX_HOSTS);
  data.vault!.unlocked = true; await nextTick();
  expect(api.startMonitor).toHaveBeenCalledTimes(MAX_HOSTS);
});
it("enters the dashboard without connecting, acknowledges alerts and shares the live detail stream", async () => {
  const { t } = i18n.global;
  const ui = useUiStore(); ui.view = "ops";
  const m = useMonitorStore();
  const click = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === t(key))!.click();
  app = createApp(OpsView);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  click("ops.board"); await nextTick();
  const picker = document.querySelector("select")!;
  picker.value = "h0"; picker.dispatchEvent(new Event("change")); await nextTick();
  expect(api.startMonitor).not.toHaveBeenCalled();
  click("pro.watchHost"); samples(4,{cpu:97}); await nextTick();
  expect(document.body.textContent).toContain("97.0%");
  click("pro.ack"); expect(m.unread).toBe(0);
  document.querySelector<HTMLButtonElement>('button[title="'+t("ops.metrics")+'"]')!.click();
  await nextTick();
  expect(document.body.textContent).toContain(t("metrics.title"));
  expect(api.startMonitor).toHaveBeenCalledOnce();
  ui.view = "files"; await nextTick();
  expect(api.stopMonitor).not.toHaveBeenCalled();
  ui.showBoard = true; ui.view = "ops"; await nextTick();
  click("pro.stopAllWatch"); await nextTick();
  expect(api.stopMonitor).toHaveBeenCalledOnce();
});

it("shows NAS snapshots even without pins, and clearing events does not dismiss the active alarm", async () => {
  const { t } = i18n.global;
  const ui = useUiStore(); ui.view = "ops";
  const nas = useNasHealthStore();
  nas.storage(nas.capture("h0")!, { model: "", version: "", build: "", volumes: [], raidReadable: true,
    arrays: [{ name: "md2", state: "degraded", members: "U_", level: "raid1", operation: "", progress: null }] });
  const click = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim().startsWith(t(key)))!.click();
  app = createApp(OpsView);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  click("ops.board"); await nextTick();
  expect(document.body.textContent).toContain("md2");
  expect(document.body.textContent).toContain(t("pro.raidState.degraded"));
  click("pro.ack"); expect(nas.unread).toBe(0);
  click("pro.alertLog"); await nextTick();
  expect(document.body.textContent).toContain(t("pro.alertRaised"));
  click("pro.clearEvents");
  expect(nas.events).toHaveLength(0);
  expect(nas.alarms).toHaveLength(1);
  expect(api.startMonitor).not.toHaveBeenCalled();
});
