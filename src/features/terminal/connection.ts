import { computed, onBeforeUnmount, ref, watch } from "vue";
import type { Terminal } from "@xterm/xterm";
import { api, savedTarget, toAppError } from "@/lib/api";
import { validPath } from "@/lib/directories";
import { shellQuote } from "@/lib/format";
import { useDataStore } from "@/stores/data";
import type { Session } from "@/stores/sessions";
import { useSettingsStore } from "@/stores/settings";
import { errorText } from "@/stores/toasts";
import { i18n } from "@/i18n";

const DELAYS = [1, 2, 5, 10, 15, 30, 30, 30];
const NETWORK = new Set(["io", "timeout", "proxy", "ssh", "dropped"]);
const STABLE_MS = 30_000;
const ACK_BYTES = 128 * 1024;

/** A pane survives a drop. Each login has its own id; old callbacks cannot
 * reopen a closed pane or route output and keystrokes into the next shell. */
export function useTerminalConnection(session: Session, term: Terminal, focus: () => void) {
  const { t } = i18n.global;
  const data = useDataStore();
  const settings = useSettingsStore();
  const limit = computed(() => {
    const n = settings.values.reconnectAttempts;
    return Number.isInteger(n) && n >= 0 && n <= DELAYS.length ? n : 5;
  });
  const destination = computed(() => {
    const host = data.hosts.find(h => h.id === session.target);
    return host && savedTarget(host);
  });
  const expected = destination.value;
  const changed = computed(() => !!expected && JSON.stringify(destination.value) !== JSON.stringify(expected));
  const idle = computed(() => session.status === "closed" || session.status === "failed");
  const connecting = computed(() => session.status === "connecting");
  const previousDir = ref("");
  const seconds = ref(0);
  const paused = ref(false);
  const attempt = ref(0);
  const reason = ref("");
  const message = computed(() => {
    if (session.status === "open") return "";
    if (changed.value) return t("pro.reconnectChanged");
    const params = { n: attempt.value, max: limit.value, name: session.title, seconds: seconds.value };
    if (paused.value) return t("pro.reconnectOffline", params);
    if (seconds.value) return t("pro.reconnectWait", params);
    if (connecting.value) return t(attempt.value ? "pro.reconnectNow" : "terminal.connecting", params);
    return reason.value;
  });
  let timer: ReturnType<typeof setInterval> | undefined;
  let id = "";
  let disposed = false;
  let openedAt: number | undefined;
  let wasOpen = false;

  // The webview's connectivity hint can be wrong on a private LAN. Only
  // pause automatic attempts; an explicit reconnect must still work.
  function pauseCountdown() {
    clearInterval(timer);
    timer = undefined;
    paused.value = seconds.value > 0;
  }
  function resumeCountdown() {
    if (disposed || !seconds.value || timer !== undefined) return;
    paused.value = false;
    const due = Date.now() + seconds.value * 1000;
    timer = setInterval(() => {
      if (navigator.onLine === false) return pauseCountdown();
      seconds.value = Math.max(0, Math.ceil((due - Date.now()) / 1000));
      if (!seconds.value) void connect();
    }, 1000);
  }
  function clearTimer() {
    window.removeEventListener("offline", pauseCountdown);
    window.removeEventListener("online", resumeCountdown);
    seconds.value = 0;
    pauseCountdown();
  }
  function cancel() {
    clearTimer();
    const old = id;
    id = "";
    session.status = "closed";
    reason.value = t("pro.reconnectStopped");
    if (old) void api.closeTerminal(old).catch(() => {});
  }
  function schedule() {
    // A container shell can involve sudo and docker exec. Re-entry is manual.
    if (session.container || !data.vault?.unlocked || changed.value || !limit.value ||
        (!expected && !session.target.startsWith("quick:"))) {
      reason.value = t("pro.reconnectStopped");
      return;
    }
    if (attempt.value >= limit.value) { reason.value = t("terminal.lost"); return; }
    seconds.value = DELAYS[attempt.value++]!;
    window.addEventListener("offline", pauseCountdown);
    window.addEventListener("online", resumeCountdown);
    if (navigator.onLine === false) pauseCountdown();
    else resumeCountdown();
  }
  function send(text: string) {
    if (id && session.status === "open" && data.vault?.unlocked !== false)
      void api.writeTerminal(id, text).catch(() => {});
  }
  function resize(cols: number, rows: number) {
    if (id && session.status === "open") void api.resizeTerminal(id, cols, rows).catch(() => {});
  }
  function reconnect() {
    if (!idle.value || disposed || changed.value) return;
    attempt.value = 0;
    void connect();
  }
  async function connect() {
    if (disposed || id) return;
    clearTimer();
    if (data.vault?.unlocked === false || changed.value || attempt.value > limit.value) return cancel();
    reason.value = "";
    session.status = "connecting";
    session.cwd = undefined;
    openedAt = undefined;
    const current = crypto.randomUUID();
    id = current;
    let unacked = 0;
    let marked = !wasOpen;
    function markShell() {
      if (marked) return;
      marked = true;
      // Reset the previous PTY's alternate screen and paste mode locally.
      // No terminal control sequence or history is sent to the remote shell.
      term.write("\x18\x1b[?1049l\x1b[!p\x1b[?2004l\r\n── " + t("pro.newShell") + " ──\r\n");
    }
    try {
      await api.openTerminal(current, session.target, {
        cols: term.cols, rows: term.rows, container: session.container, expected,
      }, bytes => {
        if (id !== current) return;
        markShell();
        term.write(bytes, () => {
          if (id !== current) return;
          unacked += bytes.length;
          if (unacked < ACK_BYTES) return;
          void api.ackTerminal(current, unacked).catch(() => {});
          unacked = 0;
        });
      }, exit => {
        if (id !== current) return;
        // The exit event may beat the terminal_open IPC response.
        id = "";
        session.status = "closed";
        if (!exit.lost) {
          previousDir.value = "";
          reason.value = t("terminal.ended");
          return;
        }
        if (openedAt !== undefined && Date.now() - openedAt >= STABLE_MS) attempt.value = 0;
        if (session.cwd && validPath(session.cwd) && !session.container && data.vault?.unlocked && !changed.value) previousDir.value = session.cwd;
        schedule();
      });
      if (id !== current) {
        // A close may have raced registration. Only close this obsolete id.
        void api.closeTerminal(current).catch(() => {});
        return;
      }
      markShell();
      wasOpen = true;
      openedAt = Date.now();
      session.status = "open";
      resize(term.cols, term.rows);
      // Only the user's original "open here" action can send an initial cd.
      const start = session.startDir;
      session.startDir = undefined;
      if (start && validPath(start)) send(`cd ${shellQuote(start)}\r`);
      focus();
    } catch (error) {
      if (id !== current) return;
      id = "";
      session.status = "failed";
      if (attempt.value && NETWORK.has(toAppError(error).code)) schedule();
      else reason.value = errorText(error);
    }
  }
  watch([() => data.vault?.unlocked, changed, limit], ([unlocked, different, max]) => {
    if (unlocked === false || different) previousDir.value = "";
    if ((connecting.value || seconds.value) &&
        (unlocked === false || different || attempt.value > max)) cancel();
  }, { flush: "sync" });
  onBeforeUnmount(() => {
    disposed = true;
    clearTimer();
    const old = id;
    id = "";
    if (old) void api.closeTerminal(old).catch(() => {});
  });
  return { connect, reconnect, cancel, send, resize, message, seconds, paused, idle, changed, previousDir };
}
