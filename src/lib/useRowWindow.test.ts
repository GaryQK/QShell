// @vitest-environment happy-dom
import { createApp, defineComponent, h, nextTick, ref } from "vue";
import { describe, expect, it } from "vitest";
import { useRowWindow } from "./useRowWindow";

function list(count: number) {
  const items = ref(Array.from({ length: count }, (_, i) => i));
  let window!: ReturnType<typeof useRowWindow<number>>;
  const host = document.createElement("div");
  createApp(defineComponent(() => {
    window = useRowWindow(() => items.value, 20);
    return () => h("div", { ref: window.setBox, onScroll: window.onScroll }, window.rows.value.map((i) => h("p", { key: i, "data-row": "" }, i)));
  })).mount(host);
  const element = host.firstElementChild as HTMLElement;
  Object.defineProperty(element, "clientHeight", { value: 200 });
  return { items, window, async scroll(top: number) { element.scrollTop = top; window.onScroll(); await nextTick(); } };
}

describe("row window", () => {
  it("renders short lists whole", () => {
    const { window } = list(100);
    expect([window.rows.value.length, window.before.value, window.after.value]).toEqual([100, 0, 0]);
  });

  it("renders the rows in view and keeps the full height", async () => {
    const { window, scroll } = list(5000);
    await scroll(40_000);
    const rows = window.rows.value;
    expect(rows).toContain(2000);
    expect(rows).toContain(2010);
    expect(rows.length).toBeLessThan(50);
    expect(window.before.value + rows.length * 20 + window.after.value).toBe(5000 * 20);
  });

  it("still shows rows after the list shrinks below the scroll position", async () => {
    const { items, window, scroll } = list(5000);
    await scroll(99_000);
    items.value = items.value.slice(0, 200);
    await nextTick();
    expect(window.rows.value.at(-1)).toBe(199);
    expect(window.rows.value.length).toBeGreaterThan(0);
    window.toTop();
    expect(window.rows.value[0]).toBe(0);
  });
});
