import { i18n } from "@/i18n";

/** Formats dates in the language of the interface, which may differ from the system's. */
export function dateFormat(options: Intl.DateTimeFormatOptions) {
  let language = "";
  let formatter: Intl.DateTimeFormat;
  return {
    format(at: number | Date): string {
      // Reading the locale here also makes templates update when it changes.
      const current = i18n.global.locale.value;
      if (current !== language) {
        language = current;
        formatter = new Intl.DateTimeFormat(current, options);
      }
      return formatter.format(at);
    },
  };
}

export const dateTime = dateFormat({ dateStyle: "medium", timeStyle: "medium" });
export const clock = dateFormat({ timeStyle: "medium" });
