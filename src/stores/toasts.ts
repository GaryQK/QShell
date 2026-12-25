import { defineStore } from "pinia";
import { ref } from "vue";
import { toAppError } from "@/lib/api";
import { i18n } from "@/i18n";
import { useUiStore } from "./ui";

export interface Toast {
  id: number;
  kind: "success" | "error";
  text: string;
}

export function errorText(error: unknown): string {
  const { t, te } = i18n.global;
  const { code, message } = toAppError(error);
  const phone = useUiStore().info.mobile && code === "timeout";
  const key = phone ? "errors.timeout_mobile" : `errors.${code}`;
  return te(key) || te(key, "en") ? t(key, { message }) : message;
}

export const useToastStore = defineStore("toasts", () => {
  const items = ref<Toast[]>([]);
  let next = 0;

  function push(kind: Toast["kind"], text: string) {
    const id = next++;
    items.value.push({ id, kind, text });
    setTimeout(() => dismiss(id), kind === "error" ? 7000 : 3000);
  }

  function dismiss(id: number) {
    items.value = items.value.filter((t) => t.id !== id);
  }

  return {
    items,
    dismiss,
    success: (text: string) => push("success", text),
    error: (error: unknown) => push("error", errorText(error)),
  };
});
