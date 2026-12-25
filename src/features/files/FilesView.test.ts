// @vitest-environment happy-dom
import { useDataStore } from "@/stores/data";
import { createPinia } from "pinia";
import { createApp, nextTick, type App } from "vue";
import { afterEach, expect, it, vi } from "vitest";
import { i18n } from "@/i18n";
import { api, type Host } from "@/lib/api";
import { useUiStore } from "@/stores/ui";
import type { Session } from "@/stores/sessions";
import FilesView from "./FilesView.vue";

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

let app: App;
const button = (label: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === label);
const { t } = i18n.global;

afterEach(() => {
  app.unmount();
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

async function mountFiles() {
  const session: Session = { id: "t", target: "quick:nas", status: "open", title: "NAS", filePath: "/sftp-home" };
  vi.spyOn(api, "closeFiles").mockResolvedValue(undefined);
  app = createApp(FilesView, { session });
  const pinia=createPinia();
  useDataStore(pinia).vault={mode:"password",unlocked:true};
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  await nextTick();
  await nextTick();
  return session;
}

it("keeps SSH listings opt-in and isolated from SFTP actions and remembered paths", async () => {
  const list = vi.spyOn(api, "listFiles")
    .mockRejectedValueOnce({ code: "sftp_unavailable", message: "refused" })
    .mockResolvedValueOnce({ path: "/", entries: [{
      name: "volume1", path: "/volume1", isDir: true, isLink: false, unreadable: false,
      size: 0, mode: null, modified: null, owner: "", group: "",
    }] })
    .mockResolvedValueOnce({ path: "/volume1", entries: [] })
    .mockResolvedValueOnce({ path: "/restored", entries: [] });
  const session = await mountFiles();
  expect(list.mock.calls).toEqual([[session.target, "/sftp-home", false]]);
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(t("errors.sftp_unavailable"));
  button(t("files.browseSsh"))!.click();
  await vi.waitFor(() => expect(button("volume1")).toBeDefined());
  expect(list).toHaveBeenLastCalledWith(session.target, "/", true);
  expect(document.querySelector(`[title="${t("files.newFile")}"]`)).toBeNull();
  expect(document.querySelector(`[title="${t("files.rename")}"]`)).toBeNull();
  button("volume1")!.click();
  await vi.waitFor(() => expect(document.querySelector<HTMLInputElement>("form input")?.value).toBe("/volume1"));
  expect(list).toHaveBeenLastCalledWith(session.target, "/volume1", true);
  expect(session.filePath).toBe("/sftp-home");
  button(t("files.retrySftp"))!.click();
  await vi.waitFor(() => expect(session.filePath).toBe("/restored"));
  expect(list).toHaveBeenLastCalledWith(session.target, "", false);
  expect(document.querySelector(`[title="${t("files.newFile")}"]`)).not.toBeNull();
});

it("retries the remembered SFTP directory after reconnect until home is explicitly chosen", async () => {
  const list = vi.spyOn(api, "listFiles")
    .mockRejectedValueOnce({code:"not_found", message:"missing"})
    .mockRejectedValueOnce({code:"denied", message:"denied"})
    .mockResolvedValue({path:"/home", entries:[]});
  const session = await mountFiles();
  button(t("common.retry"))!.click();
  await nextTick(); await nextTick();
  expect(list.mock.calls[1]).toEqual([session.target,"/sftp-home",false]);
  expect(session.filePath).toBe("/sftp-home");
  button(t("pro.reopenHome"))!.click();
  await vi.waitFor(() => expect(session.filePath).toBe("/home"));
  expect(list.mock.calls[2]).toEqual([session.target,"",false]);
});

it("does not switch protocols on ordinary permission errors", async () => {
  vi.spyOn(api, "listFiles").mockRejectedValue({ code: "denied", message: "denied" });
  await mountFiles();
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(t("errors.denied"));
  expect(button(t("files.browseSsh"))).toBeUndefined();
});

it("copies only after the destination is selected and explicitly confirmed",async()=>{
  const file={name:"source.txt",path:"/a/source.txt",isDir:false,isLink:false,unreadable:false,size:4,mode:null,modified:null,owner:"",group:""};
  vi.spyOn(api,"listFiles").mockResolvedValueOnce({path:"/a",entries:[file,{...file,name:"folder",path:"/a/folder",isDir:true}]}).mockResolvedValue({path:"/a/folder",entries:[]});
  const apply=vi.spyOn(api,"filesAction").mockResolvedValue(undefined);
  await mountFiles();
  button("source.txt")!.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true}));
  await nextTick();
  document.querySelector<HTMLButtonElement>('[role="menu"] button')!.click();
  await nextTick();
  button("folder")!.click();
  await nextTick();
  await nextTick();
  document.querySelector<HTMLButtonElement>('[title="'+t("pro.paste")+'"]')!.click();
  await vi.waitFor(()=>expect(button(t('common.continue'))).toBeDefined());
  expect(apply).not.toHaveBeenCalled();
  button(t('common.continue'))!.click();
  expect(apply).toHaveBeenCalledWith("quick:nas","/a/folder",[file.path],"copy");
});

async function mountDesktop() {
  const pinia = createPinia();
  const data = useDataStore(pinia);
  data.vault = { mode: "password", unlocked: true };
  data.hosts = ["nas", "other"].map(id => ({ id, name: id } as Host));
  useUiStore(pinia).view = "files";
  vi.spyOn(api, "pendingDownloads").mockResolvedValue([]);
  vi.spyOn(api, "closeFiles").mockResolvedValue(undefined);
  vi.spyOn(api, "localClose").mockResolvedValue(undefined);
  vi.spyOn(api, "listFiles").mockResolvedValue({ path: "/remote", entries: [{
    name: "readme", path: "/remote/readme", isDir: false, isLink: false, unreadable: false,
    size: 4, mode: null, modified: null, owner: "", group: "",
  }] });
  const pane = vi.spyOn(api, "paneTransfer").mockResolvedValue("item");
  app = createApp(FilesView);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  const choose = (id: string) => {
    const picker = document.querySelector("select")!;
    picker.value = id;
    picker.dispatchEvent(new Event("change"));
  };
  choose("nas");
  await vi.waitFor(() => expect(button(t("pro.dual"))).toBeDefined());
  button(t("pro.dual"))!.click();
  await nextTick();
  await nextTick();
  return { pane, choose };
}
const localFiles = { token: "grant", root: "root", relative: "", entries: [
  { name: "docs", isDir: true, size: 0 }, { name: "note", isDir: false, size: 1 },
] };

it("queues both directions using current folders and releases the grant on host switch", async () => {
  vi.spyOn(api, "localPick").mockResolvedValue(localFiles);
  vi.spyOn(api, "localList").mockResolvedValue({ ...localFiles, relative: "docs" });
  const { pane, choose } = await mountDesktop();
  const click = (label: string) => document.querySelector<HTMLButtonElement>('button[aria-label="'+t(label)+'"]')!.click();
  document.querySelector<HTMLInputElement>('[data-pane=local] input[type=checkbox]')!.click();
  await nextTick();
  click("pro.pushFiles");
  expect(pane.mock.calls.map(([job]) => job.source)).toEqual(["docs", "note"]);
  expect(pane.mock.calls[0][0]).toMatchObject({ target: "nas", token: "grant", targetDir: "/remote", upload: true, onConflict: "ask" });
  button("docs")!.click();
  await nextTick();
  await nextTick();
  document.querySelector<HTMLInputElement>('[aria-label=readme]')!.click();
  await nextTick();
  click("pro.pullFiles");
  expect(pane).toHaveBeenLastCalledWith({ target: "nas", token: "grant", targetDir: "docs", source: "/remote/readme", upload: false, onConflict: "ask" });
  document.querySelector<HTMLButtonElement>('[data-pane=remote] button[title="'+t("files.download")+'"]')!.click();
  expect(pane).toHaveBeenCalledTimes(4);
  expect(pane.mock.calls[3][0]).toMatchObject({ token: "grant", targetDir: "docs", source: "/remote/readme", upload: false });
  choose("other");
  await nextTick();
  expect(api.localClose).toHaveBeenCalledWith("grant");
  expect(document.querySelector('[data-pane=local]')).toBeNull();
});

it("releases a late native selection if the host changed while the picker was open", async () => {
  let deliver!: (value: typeof localFiles) => void;
  vi.spyOn(api, "localPick").mockImplementation(() => new Promise(resolve => { deliver = resolve; }));
  const { pane, choose } = await mountDesktop();
  choose("other");
  await nextTick();
  deliver(localFiles);
  await vi.waitFor(() => expect(api.localClose).toHaveBeenCalledWith("grant"));
  expect(document.querySelector('[data-pane=local]')).toBeNull();
  expect(pane).not.toHaveBeenCalled();
});

it("does not keep a local pane after the native picker is cancelled", async () => {
  vi.spyOn(api, "localPick").mockResolvedValue(null);
  const { pane } = await mountDesktop();
  await nextTick();
  expect(document.querySelector('[data-pane=local]')).toBeNull();
  expect(pane).not.toHaveBeenCalled();
});

it("only accepts a pointer drop on the opposite side and cancels with Escape", async () => {
  vi.spyOn(api, "localPick").mockResolvedValue(localFiles);
  const { pane } = await mountDesktop();
  const side = (id: string) => document.querySelector<HTMLElement>('[data-pane='+id+']')!;
  const at = vi.spyOn(document, "elementFromPoint").mockReturnValue(side("local"));
  function drag(source: string, escape = false) {
    side(source).querySelector(".cursor-grab")!.dispatchEvent(new PointerEvent("pointerdown", { button: 0, clientX: 10 }));
    window.dispatchEvent(new PointerEvent("pointermove", { clientX: 40 }));
    if (escape) window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    window.dispatchEvent(new PointerEvent("pointerup", { clientX: 40 }));
  }
  drag("local");
  drag("remote", true);
  expect(pane).not.toHaveBeenCalled();
  drag("remote");
  at.mockReturnValue(side("remote"));
  drag("local");
  expect(pane.mock.calls.map(([job]) => job.upload)).toEqual([false,true]);
});
