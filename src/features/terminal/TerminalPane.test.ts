// @vitest-environment happy-dom
import { createPinia, setActivePinia } from "pinia";
import { createApp, h, nextTick } from "vue";
import { afterEach, expect, it, vi } from "vitest";
import { i18n } from "@/i18n";
import { api, type Host } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useSettingsStore } from "@/stores/settings";
import { useSessionStore } from "@/stores/sessions";
import TerminalPane from "./TerminalPane.vue";

const screen = vi.hoisted(() => vi.fn());
// Mount the real command buffer without a WebGL renderer or SSH server.
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    unicode = {};
    write = screen;
    parser = { registerOscHandler: vi.fn() };
    loadAddon = vi.fn();
    onData = vi.fn();
    onResize = vi.fn();
    onSelectionChange = vi.fn();
    attachCustomKeyEventHandler = vi.fn();
    open = vi.fn();
    focus = vi.fn();
    dispose = vi.fn();
  },
}));
vi.mock("@xterm/addon-webgl", () => ({ WebglAddon: class { onContextLoss = vi.fn(); } }));

it("stages mapped cd for confirmation and bypasses broadcast only for that command", async () => {
  const pinia = createPinia();
  setActivePinia(pinia);
  const sessions = useSessionStore();
  sessions.open("nas", "NAS");
  sessions.split();
  sessions.toggleBroadcast(sessions.tabId!);
  const session = sessions.active!;
  const open = vi.spyOn(api, "openTerminal").mockResolvedValue(undefined);
  const write = vi.spyOn(api, "writeTerminal").mockResolvedValue(undefined);
  vi.spyOn(api, "resizeTerminal").mockResolvedValue(undefined);
  vi.spyOn(api, "closeTerminal").mockResolvedValue(undefined);
  const onTyped = vi.fn();
  const app = createApp({ render: () => h(TerminalPane, {
    session, visible: true, focused: true, divided: true, onTyped,
  }) });
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  try {
    await vi.waitFor(() => expect(session.status).toBe("open"));
    session.directoryCommand = "cd '/volume1/shared dir'";
    await nextTick();
    const buffer = document.querySelector("textarea")!;
    expect(buffer.value).toBe("cd '/volume1/shared dir'");
    expect(write).not.toHaveBeenCalled();
    buffer.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(write).toHaveBeenCalledWith(open.mock.calls[0]![0], "cd '/volume1/shared dir'\r");
    expect(onTyped).not.toHaveBeenCalled();
    buffer.value = "pwd";
    buffer.dispatchEvent(new Event("input"));
    buffer.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(onTyped).toHaveBeenCalledWith("pwd\r");
  } finally {
    app.unmount();
    document.body.replaceChildren();
    vi.restoreAllMocks();
  }
});

let cleanup: (() => void) | undefined;
afterEach(() => {
  cleanup?.();
  cleanup = undefined;
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.restoreAllMocks();
  screen.mockClear();
});
const button = (key: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === i18n.global.t(key));
async function mount(limit = 5, container?: string, opening?: typeof api.openTerminal, startDir?: string) {
  vi.useFakeTimers({toFake:["setInterval", "clearInterval", "Date"]});
  const pinia = createPinia();
  setActivePinia(pinia);
  const data = useDataStore();
  data.vault = { mode: "password", unlocked: true };
  data.hosts = [{id:"a", name:"NAS", username:"me", address:"nas", port:22, proxy:"direct", jumpHostId:null, note:"private"} as Host];
  const settings = useSettingsStore();
  settings.values.reconnectAttempts = limit;
  const sessions = useSessionStore();
  sessions.open("a", "NAS", { container, startDir });
  const session = sessions.active!;
  session.filePath = "/volume1/home";
  const open = vi.spyOn(api,"openTerminal").mockImplementation(opening ?? (async () => {}));
  const send = vi.spyOn(api,"writeTerminal").mockResolvedValue();
  const close = vi.spyOn(api,"closeTerminal").mockResolvedValue();
  vi.spyOn(api,"resizeTerminal").mockResolvedValue();
  const onTyped = vi.fn();
  const app = createApp({render: () => h(TerminalPane, {session, visible:true, focused:true, divided:false, onTyped})});
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  cleanup = () => app.unmount();
  await nextTick(); await nextTick();
  const drop = (index = open.mock.calls.length - 1) => open.mock.calls[index]![4]({ lost:true, code:null });
  return { drop, open, session, data, send, close, onTyped, settings };
}
it("keeps the pane and SFTP path, ignores stale output and requires explicit cd approval", async () => {
  const {drop, open, session, send, onTyped} = await mount();
  session.cwd = "/volume1/My files";
  drop(); await nextTick();
  expect(document.body.textContent).toContain("1/5");
  await vi.advanceTimersByTimeAsync(1000);
  expect(open).toHaveBeenCalledTimes(2);
  expect(open.mock.calls[1]![2].expected).not.toHaveProperty("note");
  expect(open.mock.calls[1]![0]).not.toBe(open.mock.calls[0]![0]);
  expect(session.filePath).toBe("/volume1/home");
  expect(session.cwd).toBeUndefined();
  expect(screen).toHaveBeenCalledTimes(1);
  open.mock.calls[0]![3](new Uint8Array([65]));
  drop(0);
  expect(session.status).toBe("open");
  expect(screen).toHaveBeenCalledTimes(1);
  button("pro.restorePath")!.click();
  await nextTick(); await nextTick();
  expect(send).not.toHaveBeenCalled();
  button("pro.batchRun")!.click();
  expect(send).toHaveBeenCalledWith(open.mock.calls[1]![0], "cd '/volume1/My files'\r");
  expect(onTyped).not.toHaveBeenCalled();
});
it("manual reconnect cancels the countdown and does not replay the initial open-here command", async () => {
  const {drop, open, send} = await mount(5, undefined, undefined, "/srv/jobs");
  expect(send).toHaveBeenCalledWith(open.mock.calls[0]![0], "cd '/srv/jobs'\r");
  drop(); await nextTick();
  button("terminal.reconnect")!.click();
  await vi.advanceTimersByTimeAsync(60000);
  expect(open).toHaveBeenCalledTimes(2);
  expect(send).toHaveBeenCalledTimes(1);
});
it("does not loop after an initial connection timeout", async () => {
  const {open,session} = await mount(5, undefined, async () => { throw {code:"timeout",message:"timeout"}; });
  await vi.advanceTimersByTimeAsync(60000);
  expect(open).toHaveBeenCalledTimes(1);
  expect(session.status).toBe("failed");
});
it("does not offer shell output containing control characters as a directory", async () => {
  const {drop, session, send} = await mount();
  session.cwd = "/tmp/old\ninvalid";
  drop(); await vi.advanceTimersByTimeAsync(1000);
  expect(session.status).toBe("open");
  expect(button("pro.restorePath")).toBeUndefined();
  expect(send).not.toHaveBeenCalled();
});
it("bounds rapid drops but resets the budget after a stable connection", async () => {
  const {drop, open} = await mount(1);
  drop(); await vi.advanceTimersByTimeAsync(31000);
  drop(); await vi.advanceTimersByTimeAsync(1000);
  expect(open).toHaveBeenCalledTimes(3);
  drop(); await vi.advanceTimersByTimeAsync(60000);
  expect(open).toHaveBeenCalledTimes(3);
  expect(document.body.textContent).toContain(i18n.global.t("terminal.lost"));
});
it("retries transient connection failures but stops immediately on authentication rejection", async () => {
  const {drop, open} = await mount();
  open.mockRejectedValueOnce({code:"timeout",message:"timeout"}).mockRejectedValueOnce({code:"auth_failed",message:"denied"});
  drop(); await vi.advanceTimersByTimeAsync(1000);
  expect(document.body.textContent).toContain("2/5");
  await vi.advanceTimersByTimeAsync(60000);
  expect(open).toHaveBeenCalledTimes(3);
  expect(document.body.textContent).toContain(i18n.global.t("errors.auth_failed"));
});
it.each(["cancel", "lock", "edited", "disabled", "unmounted", "container", "logout"])("does not reconnect after %s", async condition => {
  const {drop, open, data, settings} = await mount(5,condition === "container" ? "app" : undefined);
  if (condition === "logout") open.mock.calls[0]![4]({ lost:false,code:0 });
  else drop();
  await nextTick();
  if (condition === "cancel") button("common.cancel")!.click();
  if (condition === "lock") { data.vault!.unlocked = false; data.vault!.unlocked = true; }
  if (condition === "edited") data.hosts[0]!.address = "elsewhere";
  if (condition === "disabled") settings.values.reconnectAttempts = 0;
  if (condition === "unmounted") { cleanup!(); cleanup = undefined; }
  await vi.advanceTimersByTimeAsync(60000);
  expect(open).toHaveBeenCalledTimes(1);
});
it("ignores a late open response after login cancellation", async () => {
  let finish!: () => void;
  const {drop, open, session, close} = await mount();
  open.mockImplementationOnce(() => new Promise(resolve => {finish = resolve;}));
  drop(); await vi.advanceTimersByTimeAsync(1000);
  button("common.cancel")!.click();
  expect(close).toHaveBeenCalledWith(open.mock.calls[1]![0]);
  finish(); await nextTick();
  expect(session.status).toBe("closed");
});
it("does not resurrect a shell that exited before open returned", async () => {
  const {session} = await mount(5,undefined,async (_id,_host,_size,_out,exit) => {exit({lost:false,code:0});});
  expect(session.status).toBe("closed");
});

it("pauses an offline retry without consuming its budget or replaying input", async () => {
  const online = vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
  const { drop, open, session, send } = await mount(1);
  drop();
  await vi.advanceTimersByTimeAsync(90_000);
  expect(document.body.textContent).toContain(i18n.global.t("pro.reconnectOffline", { n:1, max:1 }));
  expect(open).toHaveBeenCalledOnce();
  online.mockReturnValue(true);
  window.dispatchEvent(new Event("online"));
  window.dispatchEvent(new Event("online"));
  await vi.advanceTimersByTimeAsync(1000);
  expect(session.status).toBe("open");
  expect(open).toHaveBeenCalledTimes(2);
  expect(send).not.toHaveBeenCalled();
});
it.each(["cancel", "lock", "manual"])("does not resume an obsolete offline countdown after %s", async action => {
  const { drop, open, data } = await mount();
  drop();
  window.dispatchEvent(new Event("offline"));
  await nextTick();
  if (action === "cancel") button("common.cancel")!.click();
  if (action === "lock") { data.vault!.unlocked = false; data.vault!.unlocked = true; }
  if (action === "manual") button("terminal.reconnect")!.click();
  window.dispatchEvent(new Event("online"));
  await vi.advanceTimersByTimeAsync(5000);
  expect(open).toHaveBeenCalledTimes(action === "manual" ? 2 : 1);
});
