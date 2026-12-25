// A shell can emit arbitrary OSC payloads. Never send them back as keystrokes.
export function oscDirectory(payload: string) {
  try {
    if (!payload.startsWith("file://")) return;
    const url = new URL(payload);
    const path = decodeURIComponent(url.pathname);
    if (validPath(path)) return path;
  } catch { /* Ignore incomplete escape sequences. */ }
}
export function validPath(path: string) {
  return path.startsWith("/") && path.length <= 4096 && !/[\x00-\x1f\x7f-\x9f]/.test(path) && !path.split("/").includes("..");
}
export function mapped(path: string, from: string, to: string) {
  if (![path, from, to].every(validPath)) return;
  const root = from.replace(/\/+$/, "");
  if (path !== root && !path.startsWith(root + "/")) return;
  return to.replace(/\/+$/, "") + path.slice(root.length) || "/";
}
