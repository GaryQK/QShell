const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 1) return "0 B";
  const power = Math.min(Math.floor(Math.log2(bytes) / 10), UNITS.length - 1);
  const value = bytes / 1024 ** power;
  return `${value.toFixed(power === 0 || value >= 100 ? 0 : 1)} ${UNITS[power]}`;
}

/** `0o755` as `rwxr-xr-x`, including the setuid, setgid and sticky bits. */
export function formatMode(mode: number): string {
  const special = [mode & 0o4000, mode & 0o2000, mode & 0o1000];
  return [6, 3, 0]
    .map((shift, index) => {
      const bits = (mode >> shift) & 7;
      const executable = (bits & 1) !== 0;
      const letter = index === 2 ? "t" : "s";
      const last = special[index] ? (executable ? letter : letter.toUpperCase()) : executable ? "x" : "-";
      return (bits & 4 ? "r" : "-") + (bits & 2 ? "w" : "-") + last;
    })
    .join("");
}

export function shellQuote(value: string): string {
  return `'${value.replaceAll("'", "'\\''")}'`;
}

export function parentPath(path: string): string {
  return path.replace(/\/+$/, "").replace(/\/[^/]*$/, "") || "/";
}
