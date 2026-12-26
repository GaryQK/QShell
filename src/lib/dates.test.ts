// @vitest-environment happy-dom
import { expect, it } from "vitest";
import { i18n } from "@/i18n";
import { dateFormat } from "./dates";

it("follows the interface language, also after it changes", () => {
  const month = dateFormat({ month: "long", timeZone: "UTC" });
  i18n.global.locale.value = "en";
  expect(month.format(0)).toBe("January");
  i18n.global.locale.value = "zh-CN";
  expect(month.format(0)).toBe("一月");
});
