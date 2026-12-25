import { availableMonitors, getCurrentWindow, PhysicalPosition, PhysicalSize } from "@tauri-apps/api/window";

export async function rememberBounds() {
  const win = getCurrentWindow();
  const key = "qshell.bounds";
  try {
    const { x, y, width, height } = JSON.parse(localStorage.getItem(key) ?? "{}");
    if ([x,y,width,height].every(Number.isSafeInteger) && width >= 360 && height >= 520) {
      const display = (await availableMonitors()).find(m => x >= m.position.x && y >= m.position.y && x+200 <= m.position.x+m.size.width && y+100 <= m.position.y+m.size.height);
      if (display && !(await win.isMaximized())) {
        await win.setSize(new PhysicalSize(Math.min(width,display.size.width),Math.min(height,display.size.height)));
        await win.setPosition(new PhysicalPosition(x,y));
      }
    }
  } catch { /* A stale monitor layout must not prevent startup. */ }
  let timer: ReturnType<typeof setTimeout>;
  function changed() {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      try {
        if (await win.isMaximized() || await win.isMinimized()) return;
        const {x,y} = await win.outerPosition();
        const {width,height} = await win.innerSize();
        localStorage.setItem(key, JSON.stringify({x,y,width,height}));
      } catch { /* Window may have closed. */ }
    },300);
  }
  const off = await Promise.all([win.onResized(changed),win.onMoved(changed)]);
  return () => {clearTimeout(timer); off.forEach(stop=>stop());};
}
