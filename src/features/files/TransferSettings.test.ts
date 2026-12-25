// @vitest-environment happy-dom
import { createPinia } from "pinia";
import { createApp, nextTick } from "vue";
import { expect, it, vi } from "vitest";
import { api } from "@/lib/api";
import { i18n } from "@/i18n";
import { useTransferStore, type Transfer } from "@/stores/transfers";
import TransferSettings from "./TransferSettings.vue";
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
it("validates per-task limits and prevents edits during a paused job", async () => {
  const policy = vi.spyOn(api,"transferPolicy").mockResolvedValue({ parallel:3, kib:0, retries:1 });
  const app = createApp(TransferSettings);
  const pinia = createPinia();
  const store = useTransferStore(pinia);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  try {
    document.querySelector("button")!.click();
    await vi.waitFor(() => expect(document.querySelector("input")).toBeTruthy());
    const save = [...document.querySelectorAll("button")].find(b => b.textContent === i18n.global.t("common.save"))!;
    const rate = document.querySelector("input")!;
    for (const value of ["1", "", "65.5", "1048577", "128"]) {
      rate.value = value;
      rate.dispatchEvent(new Event("input"));
      await nextTick();
      expect(save.disabled).toBe(value !== "128");
    }
    store.items.push({ state: "paused" } as Transfer);
    await nextTick();
    expect(save.disabled).toBe(true);
    store.items = [];
    await nextTick();
    save.click();
    expect(policy).toHaveBeenLastCalledWith({ parallel:3, kib:128, retries:1 });
  } finally { app.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); }
});
