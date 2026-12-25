import { defineStore } from "pinia";
import { ref } from "vue";
import { api, toAppError } from "@/lib/api";

/** Asks for the sudo password when an action needs it, then retries. */
export const useSudoStore = defineStore("sudo", () => {
  const request = ref<{ target: string; done: (ok: boolean) => void } | null>(null);

  async function run<T>(target: string, action: () => Promise<T>): Promise<T | undefined> {
    try {
      return await action();
    } catch (error) {
      if (toAppError(error).code !== "needs_sudo") throw error;
    }
    const ok = await new Promise<boolean>((done) => (request.value = { target, done }));
    return ok ? action() : undefined;
  }

  async function submit(password: string) {
    await api.unlockSudo(request.value!.target, password);
    finish(true);
  }

  function finish(ok: boolean) {
    const current = request.value;
    request.value = null;
    current?.done(ok);
  }

  return { request, run, submit, finish };
});
