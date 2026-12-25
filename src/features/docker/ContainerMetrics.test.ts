// @vitest-environment happy-dom
import { createPinia } from "pinia";
import { createApp, nextTick } from "vue";
import { expect, it, vi } from "vitest";
import { i18n } from "@/i18n";
import { api, type Host } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useUiStore } from "@/stores/ui";
import DockerView from "./DockerView.vue";

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
it("plots container counters from the existing poll and clears history on a host switch", async () => {
  const pinia = createPinia();
  const data = useDataStore(pinia);
  data.vault = { mode: "password", unlocked: true };
  data.hosts = ["a", "b"].map(id => ({ id, name: id } as Host));
  useUiStore(pinia).view = "docker";
  let count = 0;
  vi.spyOn(api, "docker").mockImplementation(async (host, _method, path) => {
    if (path.startsWith("/containers/json")) return [{ Id: "abc", Names: ["/demo"], Image: "demo", State: "running", Ports: [], Labels: {} }];
    if (path === "/volumes") return { Volumes: [] };
    if (path.includes("/stats?")) {
      count++;
      return { read: new Date(1700000000000 + count * 5000).toISOString(), memory_stats: { usage: host === "a" ? 2048 : 4096 },
        networks: { eth0: { rx_bytes: 10240 * count, tx_bytes: 0 } } };
    }
    return [];
  });
  vi.spyOn(api, "dockerStream").mockResolvedValue(undefined);
  vi.spyOn(api, "stopMonitor").mockResolvedValue(undefined);
  const app = createApp(DockerView);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  const choose = (name: string) => {
    const picker = document.querySelector("select")!;
    picker.value = name;
    picker.dispatchEvent(new Event("change"));
  };
  const click = (key: string) => document.querySelector<HTMLButtonElement>('button[title="'+i18n.global.t(key)+'"]')!.click();
  try {
    choose("a");
    await vi.waitFor(() => expect(document.body.textContent).toContain("2.0 KB"));
    click("pro.containerTrends");
    await vi.waitFor(() => expect(document.querySelector('[role="dialog"]')).not.toBeNull());
    expect(count).toBe(1);
    click("files.refresh");
    await vi.waitFor(() => expect(document.body.textContent).toContain("2.0 KB/s"));
    expect(document.querySelector('polyline')).not.toBeNull();
    choose("b");
    await vi.waitFor(() => expect(document.body.textContent).toContain("4.0 KB"));
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    click("pro.containerTrends");
    await nextTick();
    expect(document.body.textContent).not.toContain("2.0 KB/s");
    expect(count).toBe(3);
  } finally { app.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); }
});
