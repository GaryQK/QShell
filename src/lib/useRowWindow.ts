import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";

/** Shorter lists are cheap enough to render whole. */
const WHOLE = 120;
const OVERSCAN = 12;

/**
 * Renders only the rows near the visible part of a long list. Rows must share
 * one height, which is measured from the first element marked `data-row`.
 */
export function useRowWindow<T>(items: () => T[], estimate: number) {
  const box = ref<HTMLElement>();
  const row = ref(estimate);
  const top = ref(0);
  const height = ref(0);

  const range = computed<[number, number]>(() => {
    const count = items().length;
    if (count <= WHOLE) return [0, count];
    // A shrinking list can leave the scroll position past its end.
    const first = Math.min(Math.floor(top.value / row.value), count - 1);
    const shown = Math.ceil(height.value / row.value);
    return [Math.max(0, first - OVERSCAN), Math.min(count, first + shown + OVERSCAN)];
  });
  const rows = computed(() => items().slice(...range.value));
  const before = computed(() => range.value[0] * row.value);
  const after = computed(() => (items().length - range.value[1]) * row.value);

  function measure() {
    if (!box.value) return;
    top.value = box.value.scrollTop;
    height.value = box.value.clientHeight;
    const actual = box.value.querySelector("[data-row]")?.getBoundingClientRect().height ?? 0;
    if (actual > 0 && Math.abs(actual - row.value) > 0.1) row.value = actual;
  }
  const toTop = () => {
    if (box.value) box.value.scrollTop = 0;
    top.value = 0;
  };

  const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(measure);
  watch(box, (element, old) => {
    if (old) observer?.unobserve(old);
    if (!element) return;
    observer?.observe(element);
    measure();
  }, { flush: "post" });
  // The first rows of a new list are the ones to measure.
  watch(() => items().length > 0, (filled) => filled && void nextTick(measure));
  onBeforeUnmount(() => observer?.disconnect());

  /** Bind this with `:ref` on the scrolling element. */
  const setBox = (element: unknown) => (box.value = (element as HTMLElement | null) ?? undefined);

  return { setBox, rows, before, after, onScroll: measure, toTop };
}
