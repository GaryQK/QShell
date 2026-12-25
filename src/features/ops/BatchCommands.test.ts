// @vitest-environment happy-dom
import { createPinia } from "pinia";
import { createApp, nextTick, type App } from "vue";
import { afterEach, expect, it, vi } from "vitest";
import { api, type BatchEvent, type Host } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import { i18n } from "@/i18n";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import OpsView from "./OpsView.vue";
import NasInventory from "./NasInventory.vue";

vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn().mockResolvedValue(undefined) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
let app: App;
afterEach(() => { app.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); });
const { t } = i18n.global;
const button = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === t(key))!;
async function mount() {
  const pinia = createPinia();
  const data = useDataStore(pinia);
  data.vault = { mode: "password", unlocked: true };
  data.hosts = ["a", "b", "quick:1"].map(id => ({ id, name: id, address: id+".lan", username: "user", port: 2202 }) as Host);
  const ui = useUiStore(pinia);
  ui.view = "ops";
  app = createApp(OpsView);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  button("ops.batch").click();
  await nextTick();
  expect(button("pro.batchReview").disabled).toBe(true);
  const inputs = document.querySelectorAll<HTMLInputElement>('input[type="checkbox"]');
  expect(inputs).toHaveLength(2);
  for (const input of inputs) { input.click(); await nextTick(); }
  const editor = document.querySelector("textarea")!;
  editor.value = "date";
  editor.dispatchEvent(new Event("input"));
  await nextTick();
  button("pro.batchReview").click();
  await vi.waitFor(() => expect(button("pro.batchRun")).toBeDefined());
  return { data, ui };
}
it("requires explicit review, then shows independent live results and exit codes", async () => {
  const results: BatchEvent[] = [
    { id: "a", result: { Ok: { code: 0, stdout: "<b>OK</b>", stderr: "", truncated: false } } },
    { id: "b", result: { Ok: { code: 1, stdout: "", stderr: "bad command", truncated: true } } },
  ];
  let finish!: () => void;
  const run = vi.spyOn(api,"batchRun").mockImplementation((_id,_hosts,_command,notify) => {
    notify(results[0]!);
    return new Promise(resolve => { finish = () => resolve(results); });
  });
  const { ui } = await mount();
  expect(run).not.toHaveBeenCalled();
  const dialog = document.querySelector('[role="dialog"]')!.textContent;
  expect(dialog).toContain("user@b.lan:2202");
  expect(dialog).toContain("date");
  button("pro.batchRun").click();
  await nextTick();
  expect(ui.jobs).toBe(1);
  expect(run.mock.calls[0]![1].map(h => h.id)).toEqual(["a", "b"]);
  expect(run.mock.calls[0]![2]).toBe("date");
  expect(document.querySelector("article pre")!.textContent).toBe("<b>OK</b>");
  expect(document.querySelector("article pre b")).toBeNull();
  finish();
  await vi.waitFor(() => expect(ui.jobs).toBe(0));
  expect(document.body.textContent).toContain("exit 1");
  expect(document.body.textContent).toContain("bad command");
  expect(document.body.textContent).toContain(t("pro.batchCapped"));
});
it("keeps completed results and cancels outstanding hosts even if start arrives late", async () => {
  let finish!: () => void;
  const completed = { id: "a", result: { Ok: { code: 0, stdout: "already done", stderr: "", truncated: false } } };
  const run = vi.spyOn(api,"batchRun").mockImplementation((_id,_hosts,_command,notify) => {
    notify(completed);
    return new Promise(resolve => { finish = () => {
      notify({id:"b"});
      resolve([completed, { id: "b", result: { Err: { code: "cancelled", message: "cancelled" } } }]);
    }; });
  });
  const stop = vi.spyOn(api,"stopMonitor").mockResolvedValue();
  const { ui } = await mount();
  button("pro.batchRun").click();
  await nextTick();
  button("pro.batchStop").click();
  expect(stop).toHaveBeenCalledWith(run.mock.calls[0]![0]);
  finish();
  await vi.waitFor(() => expect(ui.jobs).toBe(0));
  expect(stop).toHaveBeenCalledTimes(2);
  const cards = document.querySelectorAll("article");
  expect(cards[0]!.textContent).toContain("already done");
  expect(cards[1]!.textContent).toContain(t("pro.batch_cancelled"));
  expect(run).toHaveBeenCalledTimes(1);
});
it("discards the confirmation when a saved endpoint changes", async () => {
  const run = vi.spyOn(api,"batchRun");
  const { data } = await mount();
  data.hosts[0]!.address = "changed";
  await vi.waitFor(() => expect(button("pro.batchRun")).toBeUndefined());
  expect(run).not.toHaveBeenCalled();
});
it("stops on vault lock, ignoring late output", async () => {
  let finish!: () => void;
  const run = vi.spyOn(api,"batchRun").mockImplementation(() => new Promise(resolve => {
    finish = () => resolve([{id:"a", result:{Ok:{code:0,stdout:"late result",stderr:"",truncated:false}}}]);
  }));
  const stop = vi.spyOn(api,"stopMonitor").mockResolvedValue();
  const { data, ui } = await mount();
  button("pro.batchRun").click();
  data.vault!.unlocked = false;
  await nextTick();
  expect(stop).toHaveBeenCalledWith(run.mock.calls[0]![0]);
  finish();
  await vi.waitFor(() => expect(ui.jobs).toBe(0));
  expect(document.body.textContent).not.toContain("late result");
});
it("only reads the requested inventory and preserves unknown states", async () => {
  const read = vi.spyOn(api,"inventory").mockResolvedValue({ sources:{ lvm:"failed", smb:"ok", packages:"unreadable" }, groups: [], shares: [{ name: "Docs", path: "/volume1/Docs" }], packages: { Drive:"unknown" }, truncated:false });
  app = createApp(NasInventory, { target:"nas" });
  app.use(createPinia()).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  expect(read).not.toHaveBeenCalled();
  button("pro.inventoryRead").click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("/volume1/Docs"));
  expect(read).toHaveBeenCalledWith("nas", false);
  expect(document.body.textContent).toContain(t("pro.pkg_unknown"));
  expect(document.body.textContent).toContain(t("pro.inventoryMissing"));
  expect(document.body.textContent).toContain(t("pro.nasProbe_unreadable"));
  button("pro.nasCopy").click();
  const summary = vi.mocked(writeText).mock.calls[0]![0];
  expect(summary).toContain("lvm: failed");
  expect(summary).toContain("shares: 1");
  expect(summary).not.toMatch(/volume1|Docs|Drive|nas/);
  button("pro.driveAdmin").click();
  expect(read).toHaveBeenLastCalledWith("nas", true);
});

it("shows only direct MD links in inventory and keeps them out of the clipboard summary", async () => {
  vi.mocked(writeText).mockClear();
  vi.spyOn(api,"inventory").mockResolvedValue({ sources:{ lvm:"ok", pvs:"ok" },
    groups: [{ name:"privateGroup", total:500, free:20, arrays:["md2"] }], shares:[], packages:{}, truncated:false });
  app = createApp(NasInventory, { target:"nas", arrays: [
    { name:"md2", level:"raid5", state:"degraded", operation:"recovery", progress:38 },
    { name:"md7", level:"raid1", state:"online" },
  ] });
  app.use(createPinia()).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  button("pro.inventoryRead").click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("/dev/md2"));
  expect(document.body.textContent).toContain(t("pro.raidState.degraded"));
  expect(document.body.textContent).toContain("38%");
  expect(document.body.textContent).not.toContain("md7");
  button("pro.nasCopy").click();
  expect(vi.mocked(writeText).mock.calls[0]![0]).not.toMatch(/privateGroup|md2|md7/);
});
