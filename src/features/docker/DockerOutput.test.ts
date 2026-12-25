// @vitest-environment happy-dom
import { createPinia } from "pinia";
import { createApp, nextTick, type App } from "vue";
import { afterEach, expect, it, vi } from "vitest";
import { save } from "@tauri-apps/plugin-dialog";
import { i18n } from "@/i18n";
import { api, type Host } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import DockerView from "./DockerView.vue";

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn() }));
const { t } = i18n.global;
let app: App;
const button = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === t(key))!;
const logText = () => document.querySelector('pre[data-selectable]')?.textContent;
function choose(el: HTMLSelectElement, value: string) {
  el.value = value;
  el.dispatchEvent(new Event("change"));
}
async function mount(center = false, tty = false) {
  const pinia = createPinia();
  const data = useDataStore(pinia);
  data.vault = { mode:"password", unlocked:true };
  data.hosts = ["a","b"].map(id => ({ id, name:id } as Host));
  const ui = useUiStore(pinia);
  ui.view = "docker";
  const streams: {id:string; path:string; send:(text:string)=>void; finish:()=>void; fail:()=>void}[] = [];
  const names = center ? ["web", "error-worker", "db", "jobs", "other"] : ["web"];
  vi.spyOn(api, "dockerReport").mockResolvedValue(tty);
  vi.spyOn(api, "docker").mockImplementation(async (_host,_method,path) => {
    if (path.startsWith("/containers/json")) return names.map((name,i) => ({
      Id: i ? "id" + i : "abc", Names:["/" + name], Image:"demo", State:"exited", Ports:[],
      Labels: i < 2 ? { "com.docker.compose.project":"shop", "com.docker.compose.service":i ? "queue" : "gateway" } : {},
    }));
    if (path === "/volumes") return { Volumes:[] };
    return [];
  });
  vi.spyOn(api,"dockerStream").mockImplementation((id,_host,_method,path,demux,send,expected) => {
    if (path.includes("/logs?")) {
      expect(demux).toBe(!tty);
      expect(id.startsWith("docker-log:")).toBe(true);
      expect(expected?.id).toBe("a");
      return new Promise<void>((finish, reject) => streams.push({
        id, path, finish, fail: () => reject(Error("unavailable")), send: text => send(new TextEncoder().encode(text)),
      }));
    }
    return new Promise(() => {});
  });
  vi.spyOn(api,"stopMonitor").mockResolvedValue(undefined);
  vi.spyOn(api,"saveTextFile").mockResolvedValue(undefined);
  app = createApp(DockerView);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  choose(document.querySelector("select")!,"a");
  const logButton = () => document.querySelector<HTMLButtonElement>('button[title="'+t('ops.logs')+'"]');
  await vi.waitFor(() => expect(logButton()).not.toBeNull());
  if (center) return { streams, data, ui };
  logButton()!.click();
  await vi.waitFor(() => expect(streams.length).toBe(1));
  return { streams, data, ui };
}
afterEach(() => { app.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); vi.mocked(save).mockReset(); });
it("filters live logs locally and exports exactly the paused, filtered snapshot", async () => {
  const { streams } = await mount();
  streams[0].send("INFO old\nERROR <b>fail</b>\nERROR FAIL\nWARNING fail\n");
  await vi.waitFor(() => expect(logText()).toContain("INFO old"));
  const q = document.querySelector<HTMLInputElement>('[role=dialog] input[type=search]')!;
  q.value = "fail"; q.dispatchEvent(new Event("input"));
  choose(document.querySelector<HTMLSelectElement>('select[aria-label="'+t('pro.logLevel')+'"]')!,"error");
  await nextTick();
  expect(document.querySelectorAll("pre mark")).toHaveLength(2);
  expect(document.querySelector("pre b")).toBeNull();
  button("pro.pause").click();
  document.querySelector<HTMLButtonElement>('button[title="'+t('pro.matchCase')+'"]')!.click();
  await nextTick();
  expect(logText()).toBe("ERROR <b>fail</b>\n");
  q.dispatchEvent(new KeyboardEvent("keydown", {key:"Enter"}));
  await nextTick();
  expect(document.querySelector("mark")?.classList.contains("bg-warning")).toBe(true);
  streams[0].send("ERROR fail again\n");
  await new Promise(resolve => setTimeout(resolve,160));
  vi.mocked(save).mockResolvedValueOnce("result.log");
  button("pro.exportLog").click();
  await vi.waitFor(() => expect(api.saveTextFile).toHaveBeenCalledWith("result.log", "ERROR <b>fail</b>\n"));
  button("pro.continueLog").click(); await nextTick();
  expect(logText()).toContain("fail again");
  expect(streams).toHaveLength(1);
});
it("restarts only on server-side options and drops late events and exports after locking", async () => {
  const { streams, data } = await mount();
  choose(document.querySelector<HTMLSelectElement>('select[aria-label="'+t('pro.lines')+'"]')!,"2000");
  await vi.waitFor(() => expect(streams).toHaveLength(2));
  expect(streams[1].path).toContain("tail=2000");
  expect(api.stopMonitor).toHaveBeenCalledWith(streams[0].id);
  streams[0].send("ignored"); streams[1].send("current");
  await vi.waitFor(() => expect(logText()).toBe("current"));
  let resolve!: (name:string) => void;
  vi.mocked(save).mockImplementationOnce(() => new Promise(r => { resolve = r; }));
  button("pro.exportLog").click();
  data.vault!.unlocked = false; await nextTick();
  expect(api.stopMonitor).toHaveBeenCalledWith(streams[1].id);
  data.vault!.unlocked = true; await nextTick();
  resolve("old.log"); await nextTick();
  expect(api.saveTextFile).not.toHaveBeenCalled();
  expect(logText()).toBeUndefined();
  expect(streams).toHaveLength(2);
});
it("stops the stream on leaving Docker", async () => {
  const { streams, ui } = await mount();
  ui.view = "files"; await nextTick();
  expect(api.stopMonitor).toHaveBeenCalledWith(streams[0].id);
  expect(logText()).toBeUndefined();
});

const checks = () => [...document.querySelectorAll<HTMLInputElement>('[role=dialog] input[type=checkbox]')];
async function pickPair(count = 5) {
  button("pro.logCenter").click();
  await vi.waitFor(() => expect(checks()).toHaveLength(count));
  checks()[0].click(); await nextTick();
  checks()[1].click(); await nextTick();
  button("pro.logStart").click();
}
it("retains choices across service searches, caps them at four and only reads on Start", async () => {
  const { streams, data } = await mount(true);
  button("pro.logCenter").click();
  await vi.waitFor(() => expect(checks()).toHaveLength(5));
  expect(button("pro.logStart").disabled).toBe(true);
  const search = document.querySelector<HTMLInputElement>('[role=dialog] input[type=search]')!;
  search.value = "QUEUE"; search.dispatchEvent(new Event("input")); await nextTick();
  expect(checks()).toHaveLength(1);
  checks()[0].click(); await nextTick();
  search.value = ""; search.dispatchEvent(new Event("input")); await nextTick();
  for (const i of [0, 2, 3]) { checks()[i].click(); await nextTick(); }
  expect(checks()[4].disabled).toBe(true);
  expect(api.dockerReport).not.toHaveBeenCalled();
  expect(streams).toHaveLength(0);
  button("pro.logStart").click();
  await vi.waitFor(() => expect(streams).toHaveLength(4));
  expect(streams.every(s => s.path.includes("timestamps=1"))).toBe(true);
  data.vault!.unlocked = false; await nextTick();
  for (const s of streams) expect(api.stopMonitor).toHaveBeenCalledWith(s.id);
});
it("scopes the picker to a Compose project and exports only the paused source without reopening streams", async () => {
  const { streams } = await mount(true);
  button("docker.compose").click(); await nextTick();
  await pickPair(2);
  await vi.waitFor(() => expect(streams).toHaveLength(2));
  streams[0].send("INFO a"); streams[1].send("WARN b\n"); streams[0].send("1\n");
  await vi.waitFor(() => expect(logText()).toBe("[error-worker] WARN b\n[web] INFO a1\n"));
  button("pro.pause").click();
  document.querySelector<HTMLButtonElement>('[role=dialog] button[title^="web · "]')!.click();
  streams[0].send("INFO later\n"); streams[1].finish(); await nextTick();
  await vi.waitFor(() => expect(logText()).toBe("[web] INFO a1\n"));
  vi.mocked(save).mockResolvedValueOnce("one.log");
  button("pro.exportLog").click();
  await vi.waitFor(() => expect(api.saveTextFile).toHaveBeenCalledWith("one.log", "[web] INFO a1\n"));
  button("pro.continueLog").click(); await nextTick();
  expect(logText()).toContain("later");
  expect(streams).toHaveLength(2);
});
it("isolates a failed stream, commits its last line and drops late callbacks after refresh", async () => {
  const { streams } = await mount(true);
  await pickPair(); await vi.waitFor(() => expect(streams).toHaveLength(2));
  streams[0].send("last"); streams[0].fail();
  await vi.waitFor(() => expect(logText()).toBe("[web] last\n"));
  expect(document.querySelector('[role=dialog] [role=alert]')?.textContent).toContain("web");
  streams[1].send("still here\n");
  await vi.waitFor(() => expect(logText()).toContain("still here"));
  checks()[0].click();
  await vi.waitFor(() => expect(streams).toHaveLength(4));
  expect(api.stopMonitor).toHaveBeenCalledWith(streams[1].id);
  streams[0].send("late\n"); streams[1].send("ignored\n"); streams[2].send("new\n");
  await vi.waitFor(() => expect(logText()).toBe("[web] new\n"));
  choose(document.querySelector("select")!,"b"); await nextTick();
  for (const s of streams.slice(2)) expect(api.stopMonitor).toHaveBeenCalledWith(s.id);
});
it("cancels pending TTY probes before they can open streams after leaving Docker", async () => {
  const { streams, ui } = await mount(true);
  let finish!: (tty:boolean)=>void;
  const probe = new Promise<boolean>(resolve => { finish = resolve; });
  vi.mocked(api.dockerReport).mockReturnValue(probe);
  await pickPair(); await vi.waitFor(() => expect(api.dockerReport).toHaveBeenCalledTimes(2));
  ui.view = "files"; await nextTick();
  for (const [id] of vi.mocked(api.dockerReport).mock.calls) expect(api.stopMonitor).toHaveBeenCalledWith(id);
  finish(false); await nextTick(); await nextTick();
  expect(streams).toHaveLength(0);
});
it("uses raw TTY streams, cancels both on close and ignores pending and late chunks", async () => {
  const { streams } = await mount(true, true);
  await pickPair(); await vi.waitFor(() => expect(streams).toHaveLength(2));
  expect(vi.mocked(api.dockerReport).mock.calls.map(c => c[2])).toEqual([
    {kind:"logTty",container:"abc"}, {kind:"logTty",container:"id1"},
  ]);
  streams[0].send("discard\n"); streams[1].send("pending");
  document.querySelector<HTMLButtonElement>('[role=dialog] button[aria-label="'+t('window.close')+'"]')!.click();
  await vi.waitFor(() => expect(logText()).toBeUndefined());
  for (const s of streams) expect(api.stopMonitor).toHaveBeenCalledWith(s.id);
  await pickPair(); await vi.waitFor(() => expect(streams).toHaveLength(4));
  streams[1].send("late\n"); streams[2].send("fresh\n");
  await vi.waitFor(() => expect(logText()).toBe("[web] fresh\n"));
});
