import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it } from "vitest";
import { useSessionStore } from "./sessions";

describe("sessions", () => {
  beforeEach(() => setActivePinia(createPinia()));

  it("keeps the tab when its first pane closes", () => {
    const s = useSessionStore();
    s.open("h", "one");
    const first = s.tabId!;
    s.split();
    s.split();
    s.toggleBroadcast(first);
    expect([s.tabs.length, s.panes(first).length]).toEqual([1, 3]);

    s.close(first);
    expect(s.tabs).toHaveLength(1);
    expect(s.tabId).toBe(s.tabs[0]!.id);
    expect(s.panes(s.tabId!)).toHaveLength(2);
    expect(s.broadcast).toEqual([s.tabId]);
    expect(s.items.some((i) => i.id === s.activeId)).toBe(true);
  });

  it("limits panes and moves to a neighbour when a tab closes", () => {
    const s = useSessionStore();
    for (const title of ["a", "b", "c"]) s.open("h", title);
    for (let i = 0; i < 6; i++) s.split();
    expect(s.panes(s.tabId!)).toHaveLength(4);
    s.closeTab(s.tabId!);
    expect(s.items.find((i) => i.id === s.tabId)?.title).toBe("b");
    s.closeTab(s.tabId!);
    s.closeTab(s.tabId!);
    expect(s.tabId).toBeNull();
    expect(s.items).toHaveLength(0);
  });

  it("reorders whole groups without replacing a pane or changing focus", () => {
    const s = useSessionStore();
    s.open("a","one");
    const a=s.tabId!;
    s.split();
    const child=s.active!;
    s.open("b","two");
    const b=s.tabId!;
    s.reorder(a,b);
    expect(s.tabs.map(t=>t.id)).toEqual([b,a]);
    expect(s.panes(a)).toHaveLength(2);
    expect(s.activeId).toBe(b);
    s.tabId=a;
    expect(s.active).toBe(child);
  });

  it("cycles through tabs and the library", () => {
    const s = useSessionStore();
    s.open("h", "a");
    s.open("h", "b");
    s.cycle(1);
    expect(s.tabId).toBeNull();
    s.cycle(-1);
    expect(s.items.find((i) => i.id === s.tabId)?.title).toBe("b");
  });
});
