// @vitest-environment happy-dom
import { EditorView } from "codemirror";
import { createPinia } from "pinia";
import { createApp, h, nextTick, ref, type App } from "vue";
import { afterEach, expect, it, vi } from "vitest";
import { i18n } from "@/i18n";
import { api } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import FileEditor from "./FileEditor.vue";

const { t } = i18n.global;
const file = { name: "config.txt", path: "/config.txt" };
const first = { text: "old\n", revision: "v1", identity: "same-peer-and-file" };
const changed = { ...first, text: "remote\n", revision: "v2" };
const button = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === t(key));
const suppress = (e: Event) => e.stopImmediatePropagation();
let app: App;
afterEach(() => {
  app.unmount();
  document.removeEventListener("selectionchange", suppress, true);
  document.body.replaceChildren();
  vi.restoreAllMocks();
});
async function mount(id = "nas") {
  document.addEventListener("selectionchange", suppress, true);
  const target = ref(id);
  const read = vi.spyOn(api, "readText").mockResolvedValueOnce(first).mockResolvedValue(changed);
  const write = vi.spyOn(api, "writeText").mockResolvedValue("v3");
  const pinia = createPinia(), data = useDataStore(pinia);
  data.vault = { mode: "password", unlocked: true };
  app = createApp({ render: () => h(FileEditor, { target: target.value, file }) });
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  await vi.waitFor(() => expect(document.querySelector(".cm-content")).not.toBeNull());
  const editor = EditorView.findFromDOM(document.querySelector(".cm-content")!)!;
  editor.dispatch({ changes: { from: 0, to: editor.state.doc.length, insert: "draft\n" } });
  await nextTick();
  return { editor, read, write, target, data };
}
async function conflict(write: Awaited<ReturnType<typeof mount>>["write"]) {
  write.mockRejectedValueOnce({ code: "conflict", message: "conflict" });
  button("common.save")!.click();
  await vi.waitFor(() => expect(button("pro.fileCompare")).toBeDefined());
  expect(button("files.overwrite")).toBeUndefined();
  button("pro.fileCompare")!.click();
}
it("compares the latest server version and requires a separate revision-checked save", async () => {
  const { editor, write } = await mount();
  await conflict(write);
  await vi.waitFor(() => expect(button("pro.fileRebase")).toBeDefined());
  expect(document.querySelectorAll("pre")[0].textContent).toContain("remote");
  expect(document.querySelectorAll("pre")[1].textContent).toContain("draft");
  button("pro.fileRebase")!.click(); await nextTick();
  expect(editor.state.sliceDoc()).toBe("draft\n");
  expect(write.mock.calls).toEqual([["nas", file.path, "draft\n", "v1", false]]);
  button("common.save")!.click();
  await vi.waitFor(() => expect(useUiStore().dirtyEditors).toBe(0));
  expect(write).toHaveBeenLastCalledWith("nas", file.path, "draft\n", "v2", false);
});
it("loads the server version into the editor without resubmitting a write", async () => {
  const { editor, write, read } = await mount();
  read.mockResolvedValueOnce({ ...changed, text: "remote\r\n" });
  await conflict(write);
  await vi.waitFor(() => expect(button("pro.fileReload")).toBeDefined());
  button("pro.fileReload")!.click(); await nextTick();
  expect(editor.state.sliceDoc()).toBe("remote\r\n");
  expect(useUiStore().dirtyEditors).toBe(0);
  expect(write).toHaveBeenCalledOnce();
});
it("never rebases a draft onto a changed SSH peer or symlink target", async () => {
  const { read, write, editor } = await mount();
  read.mockResolvedValueOnce({ ...changed, identity: "different" });
  await conflict(write);
  await vi.waitFor(() => expect(document.body.textContent).toContain(t("pro.fileIdentity")));
  expect(button("pro.fileRebase")).toBeUndefined();
  expect(editor.state.sliceDoc()).toBe("draft\n");
});
it("restores local history to the draft only and opts into encrypted backups explicitly", async () => {
  const { editor, write } = await mount();
  const history = vi.spyOn(api, "textHistory").mockResolvedValue([{ at: 1, text: "older\n" }]);
  const backup = document.querySelector<HTMLInputElement>('input[type="checkbox"]')!;
  expect(backup.checked).toBe(false);
  backup.click(); button("pro.fileArchive")!.click();
  await vi.waitFor(() => expect(button("pro.archiveRestore")).toBeDefined());
  expect(history).toHaveBeenCalledWith("nas", file.path, "v1", false);
  button("pro.archiveRestore")!.click(); await nextTick();
  expect(editor.state.sliceDoc()).toBe("older\n");
  expect(write).not.toHaveBeenCalled();
  button("common.save")!.click();
  expect(write).toHaveBeenCalledWith("nas", file.path, "older\n", "v1", true);
});
it("does not persist quick connections or send an open draft to a new target", async () => {
  const { write, target } = await mount("quick:test");
  expect(button("pro.fileArchive")).toBeUndefined();
  expect(document.querySelector('input[type="checkbox"]')).toBeNull();
  target.value = "other"; await nextTick();
  expect(button("common.save")!.disabled).toBe(true);
  expect(write).not.toHaveBeenCalled();
});
it("drops a late conflict comparison after lock, without losing the draft", async () => {
  const { read, write, data, editor } = await mount();
  let finish!: (value: typeof first) => void;
  read.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  await conflict(write);
  data.vault!.unlocked = false; await nextTick();
  finish(changed); await nextTick();
  data.vault!.unlocked = true; await nextTick();
  expect(button("pro.fileRebase")).toBeUndefined();
  expect(editor.state.sliceDoc()).toBe("draft\n");
});
