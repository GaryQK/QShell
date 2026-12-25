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

const path = "/volume1/demo/compose.yaml";
const compose = { name: "demo", directory: "/volume1/demo", files: [path], path };
const original = "services: {}\n";
const { t } = i18n.global;
const button = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === t(key));
// happy-dom fires selectionchange synchronously inside CodeMirror updates,
// unlike browsers. This suite exercises editing, not selection tracking.
const suppressSelection = (event: Event) => event.stopImmediatePropagation();
let app: App;
afterEach(() => {
  app.unmount();
  document.removeEventListener("selectionchange", suppressSelection, true);
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

async function openEditor(target = "nas") {
  document.addEventListener("selectionchange", suppressSelection, true);
  const opened = ref(false);
  const read = vi.spyOn(api, "readCompose").mockResolvedValue({ text: original, revision: "v1" });
  const edit = vi.spyOn(api, "editCompose").mockResolvedValue("v2");
  vi.spyOn(api, "readText");
  vi.spyOn(api, "writeText");
  vi.spyOn(api, "compose");
  const file = { name: "compose.yaml", path };
  app = createApp({ render: () => h(FileEditor, { target, host: "NAS", compose, file: opened.value ? file : null }) });
  app.use(createPinia()).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  opened.value = true;
  await vi.waitFor(() => expect(document.querySelector(".cm-content")).not.toBeNull());
  expect(read).toHaveBeenCalledWith(target, compose);
  expect(api.readText).not.toHaveBeenCalled();
  const editor = EditorView.findFromDOM(document.querySelector(".cm-content")!)!;
  editor.dispatch({ changes: { from: 0, insert: "# change\n" } });
  await nextTick();
  return { editor, edit };
}

it("previews Ctrl+S edits, checks before saving and never deploys", async () => {
  const { editor, edit } = await openEditor();
  editor.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "s", ctrlKey: true, bubbles: true, cancelable: true }));
  await vi.waitFor(() => expect(button("pro.checkAndSave")).toBeDefined());
  expect(edit).not.toHaveBeenCalled();
  expect(document.querySelector("pre")?.textContent).toContain("# change");
  button("pro.checkAndSave")!.click();
  await vi.waitFor(() => expect(useUiStore().dirtyEditors).toBe(0));
  expect(edit).toHaveBeenCalledWith("nas", compose, "# change\n" + original, "v1", true);
  expect(api.writeText).not.toHaveBeenCalled();
  expect(api.compose).not.toHaveBeenCalled();
  expect(useUiStore().jobs).toBe(0);
});

it("keeps changes and offers no force overwrite on a stale Compose revision", async () => {
  const { edit } = await openEditor();
  edit.mockRejectedValue({ code: "conflict", message: "changed" });
  button("common.save")!.click();
  await vi.waitFor(() => expect(button("pro.checkAndSave")).toBeDefined());
  button("pro.checkAndSave")!.click();
  await vi.waitFor(() => expect(document.querySelector('[role="alert"]')?.textContent).toContain(t("pro.composeConflict")));
  expect(useUiStore().dirtyEditors).toBe(1);
  expect(button("files.overwrite")).toBeUndefined();
  expect(api.writeText).not.toHaveBeenCalled();
});

const previous = "# older\nservices: {}\n";
const archive = [{ at: 1000, text: previous }];
it("reads encrypted history on demand and restores only a draft until reviewed", async () => {
  const history = vi.spyOn(api,"composeHistory").mockResolvedValue(archive);
  const { editor, edit } = await openEditor();
  expect(history).not.toHaveBeenCalled();
  button("pro.composeArchive")!.click();
  await vi.waitFor(() => expect(button("pro.archiveRestore")).toBeDefined());
  expect(history).toHaveBeenCalledWith("nas", compose, "v1", false);
  expect(document.querySelector("pre.text-success")?.textContent).toContain("# older");
  expect(document.querySelector("pre.text-danger")?.textContent).toContain("# change");
  button("pro.archiveRestore")!.click();
  await nextTick();
  expect(editor.state.sliceDoc()).toBe(previous);
  expect(edit).not.toHaveBeenCalled();
  button("common.save")!.click();
  await vi.waitFor(() => expect(button("pro.checkAndSave")).toBeDefined());
  button("pro.checkAndSave")!.click();
  await vi.waitFor(() => expect(edit).toHaveBeenCalledWith("nas", compose, previous, "v1", true));
  expect(api.compose).not.toHaveBeenCalled();
});

it("confirms clearing the current archive without saving or replacing a draft", async () => {
  const history = vi.spyOn(api,"composeHistory").mockResolvedValueOnce(archive).mockResolvedValue([]);
  const { editor, edit } = await openEditor();
  button("pro.composeArchive")!.click();
  await vi.waitFor(() => expect(button("pro.archiveClear")).toBeDefined());
  button("pro.archiveClear")!.click();
  await nextTick();
  expect(history).toHaveBeenCalledTimes(1);
  button("pro.archiveConfirmClear")!.click();
  await vi.waitFor(() => expect(document.body.textContent).toContain(t("pro.archiveEmpty")));
  expect(history).toHaveBeenLastCalledWith("nas", compose, "v1", true);
  expect(editor.state.sliceDoc()).toBe("# change\n" + original);
  expect(edit).not.toHaveBeenCalled();
});

it("discards a late history response after vault lock", async () => {
  let finish!: (data:typeof archive) => void;
  vi.spyOn(api,"composeHistory").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  const { editor } = await openEditor();
  const data = useDataStore();
  data.vault = { mode: "password", unlocked:true };
  await nextTick();
  button("pro.composeArchive")!.click();
  data.vault.unlocked = false;
  await nextTick();
  finish(archive);
  await nextTick();
  data.vault.unlocked = true;
  await nextTick();
  expect(button("pro.archiveRestore")).toBeUndefined();
  expect(document.body.textContent).not.toContain("# older");
  expect(editor.state.sliceDoc()).toBe("# change\n" + original);
});

it("does not offer persistent history for quick connections", async () => {
  await openEditor("quick:one");
  expect(button("pro.composeArchive")).toBeUndefined();
  expect(document.body.textContent).toContain(t("pro.archiveTemporary"));
});
