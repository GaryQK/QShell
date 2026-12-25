// @vitest-environment happy-dom
import { createPinia, setActivePinia } from "pinia";
import { createApp, h, nextTick, ref, type App } from "vue";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import AppDialog from "@/components/ui/AppDialog.vue";
import { i18n } from "@/i18n";
import { useDataStore } from "@/stores/data";
import { useSessionStore } from "@/stores/sessions";
import { useUiStore } from "@/stores/ui";
import { useWorkspaceKeys } from "./useWorkspaceKeys";

function press(code: string, modifiers: KeyboardEventInit = {}) {
  const event = new KeyboardEvent("keydown", { code, bubbles: true, cancelable: true, ...modifiers });
  document.querySelector(".xterm")!.dispatchEvent(event);
  return event.defaultPrevented;
}
const chord = { ctrlKey: true, shiftKey: true };

describe("terminal workspace", () => {
  let app: App;
  const modal = ref(false);
  const newHost = vi.fn();
  const buffer = vi.fn();
  beforeEach(() => {
    const pinia = createPinia();
    setActivePinia(pinia);
    useDataStore().vault = { mode: "password", unlocked: true };
    modal.value = false;
    app = createApp({ setup() {
      useWorkspaceKeys(newHost, buffer);
      return () => h("div", { class: "xterm" }, [h(AppDialog, {
        open: modal.value, title: "Test", "onUpdate:open": (open: boolean) => modal.value = open,
      })]);
    }});
    app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  });
  afterEach(() => {
    app.unmount();
    document.body.replaceChildren();
    vi.clearAllMocks();
  });

  it("keeps SFTP state and path on the original tab across duplicate and cycle", () => {
    const s = useSessionStore();
    s.open("quick:test", "NAS");
    s.active!.filePath = "/volume1";
    s.active!.filesOpen = true;
    expect(press("KeyE", chord)).toBe(true);
    expect(s.filesOpen).toBe(false);
    press("KeyT", chord);
    expect(s.tabs).toHaveLength(2);
    expect(s.active!.target).toBe("quick:test");
    expect(s.active!.filePath).toBeUndefined();
    press("Tab", chord);
    expect(s.active!.filePath).toBe("/volume1");
    expect(s.filesOpen).toBe(false);
    press("Digit2", { altKey: true });
    press("KeyW", chord);
    expect(s.tabs).toHaveLength(1);
    press("Digit0", { altKey: true });
    expect(s.tabId).toBeNull();
  });

  it("preserves shell control keys and ignores input when locked", () => {
    const ui = useUiStore();
    useSessionStore().open("h", "host");
    expect(press("KeyK", { ctrlKey: true })).toBe(false);
    expect(press("KeyC", { ctrlKey: true })).toBe(false);
    press("KeyK", chord);
    expect(ui.paletteOpen).toBe(true);
    press("KeyK", chord);
    press("KeyB", { altKey: true });
    expect(buffer).toHaveBeenCalledOnce();
    press("KeyN", chord);
    expect(newHost).toHaveBeenCalledOnce();
    press("F1");
    expect(ui.shortcutsOpen).toBe(true);
    useDataStore().vault!.unlocked = false;
    expect(press("KeyW", chord)).toBe(false);
    expect(useSessionStore().tabs).toHaveLength(1);
  });

  it("hides open dialogs on lock without losing their state", async()=>{
    modal.value=true;
    await vi.waitFor(()=>expect(document.querySelector('[role="dialog"][data-state="open"]')).not.toBeNull());
    useDataStore().vault!.unlocked=false;
    await vi.waitFor(()=>expect(document.querySelector('[role="dialog"][data-state="open"]')).toBeNull());
    expect(modal.value).toBe(true);
    useDataStore().vault!.unlocked=true;
    await vi.waitFor(()=>expect(document.querySelector('[role="dialog"][data-state="open"]')).not.toBeNull());
  });

  it("blocks tab commands behind a dialog and dismisses it on outside press", async () => {
    const s = useSessionStore();
    s.open("h", "host");
    modal.value = true;
    await nextTick();
    await vi.waitFor(() => expect(document.querySelector('[role="dialog"]')).not.toBeNull());
    press("KeyW", chord);
    expect(s.tabs).toHaveLength(1);
    // Reka attaches its outside listener after the opening pointer event.
    await new Promise(resolve => window.setTimeout(resolve, 0));
    const overlay = document.querySelector(".q-overlay")!;
    overlay.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse" }));
    await vi.waitFor(() => expect(modal.value).toBe(false));
  });
});
