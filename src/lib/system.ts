/** Provided by MainActivity.kt on Android and absent everywhere else. */
interface SystemBridge {
  setDark(dark: boolean): void;
  requestLocalNetwork(): void;
}

export const system = (globalThis as { QShellSystem?: SystemBridge }).QShellSystem;
