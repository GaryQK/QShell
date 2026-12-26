import { Channel, invoke } from "@tauri-apps/api/core";

export type AuthKind = "password" | "key" | "agent" | "ask";
export type ProxyKind = "socks5" | "socks4a" | "http" | "command";

export interface Host {
  id: string;
  name: string;
  address: string;
  port: number;
  username: string;
  auth: AuthKind;
  group: string;
  tags: string[];
  note: string;
  favorite: boolean;
  proxy: string;
  jumpHostId: string | null;
  hasSecret: boolean;
  lastUsedAt: number | null;
}

/** Secret fields: omit to keep, empty string to clear, anything else to replace. */
export interface HostInput extends Omit<Host, "id" | "hasSecret" | "lastUsedAt"> {
  id?: string;
  password?: string;
  privateKey?: string;
  passphrase?: string;
}

export interface Proxy {
  id: string;
  name: string;
  kind: ProxyKind;
  address: string;
  port: number;
  username: string;
  hasPassword: boolean;
}

export interface ProxyInput extends Omit<Proxy, "id" | "hasPassword"> {
  id?: string;
  password?: string;
}

export interface VaultStatus {
  mode: "setupRequired" | "keychain" | "password";
  unlocked: boolean;
}

export interface ConfigHost {
  alias: string;
  address: string;
  port: number;
  username: string;
  identityFile: string | null;
  proxyJump: string | null;
}

export type Question =
  | { kind: "hostKey"; address: string; port: number; algorithm: string; fingerprint: string; previous: string[] }
  | { kind: "command"; host: string; command: string }
  | { kind: "password"; host: string; username: string; retry: boolean }
  | { kind: "passphrase"; host: string; retry: boolean }
  | { kind: "keyboard"; host: string; name: string; instructions: string; fields: { label: string; echo: boolean }[] };

export interface TerminalExit {
  code: number | null;
  lost: boolean;
}

export interface ComposeDocument {
  name: string;
  directory: string;
  files: string[];
  path: string;
}

export interface LocalListing {
  token: string;
  root: string;
  relative: string;
  entries: { name: string; isDir: boolean; size: number }[];
}

export interface MetricPoint {
  at: number;
  count: number;
  cpu: number;
  memory: number;
  rx: number | null;
  tx: number | null;
  reading: number | null;
  writing: number | null;
  temperature: number | null;
}
export interface MetricHistory {
  enabled: boolean;
  start: number;
  end: number;
  step: number;
  points: MetricPoint[];
}
export type HistoryAction = "read" | "enable" | "pause" | "clear";
export type HistoryWindow = 1 | 24 | 168;
type TransferArgs = { target: string; upload: boolean; source: string; targetDir: string; onConflict: OnConflict };

export interface FileEntry {
  name: string;
  path: string;
  isDir: boolean;
  isLink: boolean;
  size: number;
  modified: number | null;
  mode: number | null;
  owner: string;
  group: string;
  unreadable: boolean;
}

export interface Drive {
  name: string;
  model: string;
  bytes: number | null;
  health: "unknown" | "passed" | "failed" | "warning" | "denied" | "standby" | "timeout";
  temperature: number | null;
  hours: number | null;
  reallocated: number | null;
  pending: number | null;
  uncorrectable: number | null;
  mediaErrors: number | null;
  warning: number | null;
}
export interface DriveSnapshot { available: boolean; truncated: boolean; drives: Drive[] }

export interface NasStorage {
  raidReadable?: boolean;
  model: string;
  version: string;
  build: string;
  volumes: { mount: string; total: number; used: number; free: number; percent: number }[];
  arrays: { name: string; level: string; state: "online" | "degraded" | "inactive" | "active" | "unknown";
    members: string; operation: string; progress: number | null }[];
}

export interface PendingDownload {
  upload: boolean;
  id: string;
  target: string;
  source: string;
  destination: string;
  part: string;
  total: number;
  done: number;
  available: boolean;
}

export interface TransferUpdate {
  recoverable?: boolean;
  checking?: number;
  resumes?: number;
  id: string;
  name: string;
  direction: "upload" | "download";
  done: number;
  total: number;
  state: "queued" | "running" | "paused" | "done" | "cancelled" | "failed";
  error?: AppError;
}

export type OnConflict = "ask" | "overwrite" | "rename";

export interface Sample {
  host: string;
  os: string;
  kernel: string;
  uptime: number;
  cpu: number;
  cores: number[];
  load: [number, number, number];
  memUsed: number;
  memTotal: number;
  swapUsed: number;
  swapTotal: number;
  rx: number;
  tx: number;
  temperature?: number | null;
  io?: [number, number] | null;
  interfaces?: Record<string, [number, number]>;
  rxTotal: number;
  txTotal: number;
  tcp: [number, number, number] | null;
  top: { pid: number; name: string; cpu: number }[];
  disks: { mount: string; used: number; total: number }[];
}

export interface Process {
  pid: number;
  ppid: number;
  user: string;
  cpu: number;
  mem: number;
  rss: number;
  state: string;
  elapsed: string;
  command: string;
}

export interface Service {
  name: string;
  description: string;
  active: string;
  sub: string;
  startup: string;
}

export type ServiceAction = "start" | "stop" | "restart" | "reload" | "enable" | "disable";

export interface Schedules {
  crontab: string;
  editable: boolean;
  dsm: string | null;
  system: [name: string, body: string][];
  timers: string;
}

export interface Snippet {
  id: string;
  title: string;
  command: string;
}

export interface AuditEntry {
  at: number;
  kind: string;
  subject: string;
  detail: string;
}

export interface KnownHost {
  address: string;
  port: number;
  algorithm: string;
  fingerprint: string;
  addedAt: number;
}

export type SyncBackend =
  | { kind: "off" }
  | { kind: "webdav"; url: string; username: string; password: string; allowInvalidCerts: boolean }
  | { kind: "folder"; path: string };

export interface SyncStatus {
  backend: SyncBackend;
  hasPassphrase: boolean;
  auto: boolean;
  settings: boolean;
  lastSync: number | null;
}

export interface SyncInput {
  backend: SyncBackend;
  passphrase?: string;
  auto: boolean;
  settings: boolean;
}

export type ForwardKind = "local" | "remote" | "dynamic";

export interface Forward {
  id: string;
  hostId: string;
  kind: ForwardKind;
  bindAddress: string;
  bindPort: number;
  targetAddress: string;
  targetPort: number;
}

export interface AppError {
  code: string;
  message: string;
}

export function toAppError(error: unknown): AppError {
  if (typeof error === "object" && error !== null && "code" in error && "message" in error) {
    return { code: String(error.code), message: String(error.message) };
  }
  return { code: "unknown", message: String(error) };
}

export interface AppUpdate {
  version: string;
  notes: string;
  installable: boolean;
}
export interface UpdateProgress {
  downloaded: number;
  total: number | null;
}

export interface TransferPolicy { parallel: number; kib: number; retries: number }
export interface NasInventory {
  sources: Partial<Record<"lvm" | "pvs" | "smb" | "packages" | "units", "ok" | "missing" | "failed" | "unreadable" | "partial">>;
  groups: { name: string; total: number; free: number; arrays?: string[] }[];
  shares: { name: string; path: string }[];
  packages: Record<string, string>;
  truncated: boolean;
}
/** Only the confirmed endpoint fields cross IPC, never credentials or notes. */
export function savedTarget({ id, name, address, username, port, proxy, jumpHostId }: Host) {
  return { id, name, address, username, port, proxy, jumpHostId };
}
export type SavedTarget = ReturnType<typeof savedTarget>;
export type DockerReportQuery = {kind: "usage"} | {kind: "logTty"; container: string} | {kind: "original"; container: string} | {kind: "digest"; reference: string};
export type UsagePart = "images" | "containers" | "volumes" | "cache";
export type DockerUsage = Partial<Record<UsagePart, {
  total: number;
  uncertain: number;
  rows: { id: string; label: string | null; bytes: number | null }[];
}>>;
export type DockerReportResult<Q extends DockerReportQuery> = Q extends {kind: "usage"} ? DockerUsage
  : Q extends {kind: "logTty"} ? boolean
  : Q extends {kind: "original"} ? {tag: string | null; imageId: string | null} : string | null;
export interface BatchOutput { code: number | null; stdout: string; stderr: string; truncated: boolean }
export interface BatchEvent { id: string; result?: { Ok: BatchOutput } | { Err: AppError } }

export const api = {
  activeJobs: () => invoke<boolean>("active_jobs"),
  tray: () => invoke<void>("hide_to_tray"),
  checkUpdate: () => invoke<AppUpdate | null>("update_check"),
  downloadUpdate: (version: string, progress: (event: UpdateProgress) => void) =>
    invoke<void>("update_download", { version, progress: new Channel<UpdateProgress>(progress) }),
  installUpdate: (version: string, onExit: boolean) => invoke<void>("update_install", { version, onExit }),
  vaultInitialize: () => invoke<VaultStatus>("vault_initialize"),
  vaultUnlock: (password: string) => invoke<VaultStatus>("vault_unlock", { password }),
  vaultLock: () => invoke<VaultStatus>("vault_lock"),
  vaultSetPassword: (password: string, current?: string) =>
    invoke<VaultStatus>("vault_set_password", { password, current }),
  vaultRemovePassword: (current: string) => invoke<VaultStatus>("vault_remove_password", { current }),

  hosts: () => invoke<Host[]>("hosts_list"),
  saveHost: (input: HostInput) => invoke<Host>("host_save", { input }),
  setFavorite: (id: string, favorite: boolean) => invoke<void>("host_set_favorite", { id, favorite }),
  deleteHost: (id: string) => invoke<void>("host_delete", { id }),

  proxies: () => invoke<Proxy[]>("proxies_list"),
  saveProxy: (input: ProxyInput) => invoke<Proxy>("proxy_save", { input }),
  deleteProxy: (id: string) => invoke<void>("proxy_delete", { id }),
  defaultProxy: () => invoke<string | null>("proxy_default"),
  setDefaultProxy: (id: string | null) => invoke<void>("proxy_set_default", { id }),
  testProxy: (id: string, host: string, port: number) => invoke<number>("proxy_test", { id, host, port }),

  previewConfig: (text?: string) =>
    invoke<{ hosts: ConfigHost[]; skipped: string[] }>("ssh_config_preview", { text }),
  importConfig: (aliases: string[], text?: string) =>
    invoke<{ imported: number; missingKeys: string[] }>("ssh_config_import", { aliases, text }),

  answerPrompt: (id: string, answers: string[] | null) => invoke<void>("prompt_answer", { id, answers }),
  quickConnect: (address: string, password?: string) =>
    invoke<{ id: string; label: string; address: string; port: number; username: string }>("quick_connect", { address, password }),

  openTerminal(
    id: string,
    target: string,
    size: { cols: number; rows: number; container?: string; expected?: SavedTarget },
    onData: (data: Uint8Array) => void,
    onExit: (exit: TerminalExit) => void,
  ) {
    const output = new Channel<ArrayBuffer | number[]>((data) => onData(new Uint8Array(data)));
    const exit = new Channel<TerminalExit>(onExit);
    return invoke<void>("terminal_open", { id, target, ...size, output, exit });
  },
  writeTerminal: (id: string, data: string) => invoke<void>("terminal_write", { id, data }),
  resizeTerminal: (id: string, cols: number, rows: number) =>
    invoke<void>("terminal_resize", { id, cols, rows }),
  ackTerminal: (id: string, bytes: number) => invoke<void>("terminal_ack", { id, bytes }),
  closeTerminal: (id: string) => invoke<void>("terminal_close", { id }),

  listFiles: (target: string, path: string, sshOnly = false) =>
    invoke<{ path: string; entries: FileEntry[] }>("files_list", { target, path, sshOnly }),
  closeFiles: (target: string) => invoke<void>("files_close", { target }),
  createDir: (target: string, dir: string, name: string) => invoke<void>("files_create_dir", { target, dir, name }),
  createFile: (target: string, dir: string, name: string) => invoke<void>("files_create_file", { target, dir, name }),
  renameFile: (target: string, path: string, name: string) => invoke<void>("files_rename", { target, path, name }),
  chmod: (target: string, path: string, mode: number) => invoke<void>("files_chmod", { target, path, mode }),
  filesAction: (target: string, dir: string, paths: string[], action: "copy" | "move" | "pack" | "extract") =>
    invoke<void>("files_action", { target, dir, paths, action }),
  deleteFiles: (target: string, paths: string[]) => invoke<void>("files_delete", { target, paths }),
  readText: (target: string, path: string) =>
    invoke<{ text: string; revision: string; identity: string }>("files_read_text", { target, path }),
  writeText: (target: string, path: string, text: string, revision: string, backup: boolean) =>
    invoke<string>("files_write_text", { target, path, text, revision, backup }),
  textHistory: (target: string, path: string, revision: string, clear = false) =>
    invoke<{at: number; text: string}[]>("files_text_history", {target, path, revision, clear}),
  metricHistory: (target: string, hours: HistoryWindow, action: HistoryAction = "read") =>
    invoke<MetricHistory>("metric_history", { target, hours, action }),
  localPick: () => invoke<LocalListing | null>("local_pick"),
  localList: (token: string, relative: string) => invoke<LocalListing>("local_list", { token, relative }),
  localClose: (token: string) => invoke<void>("local_close", { token }),
  paneTransfer: (request: TransferArgs & { token: string }) => invoke<string>("pane_transfer", { request }),
  startTransfer: (args: TransferArgs) =>
    invoke<string>("transfer_start", args),
  /** Copies a file picked in the web page to a place the backend can read. */
  async stageUpload(id: string, file: File): Promise<string> {
    // A multiple of three, so that the pieces need no padding.
    const CHUNK = 3 * 512 * 1024;
    let path = "";
    for (let at = 0; at === 0 || at < file.size; at += CHUNK) {
      const url = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(reader.result as string);
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(file.slice(at, at + CHUNK));
      });
      path = await invoke<string>("upload_stage", { id, name: file.name, data: url.split(",")[1] ?? "" });
    }
    return path;
  },
  unstageUpload: (id: string) => invoke<void>("upload_unstage", { id }),
  saveUpload: (target: string, source: string, targetDir: string) => invoke<string>("upload_save", { target, source, targetDir }),
  continueUpload: (id: string) => invoke<string>("upload_continue", { id }),
  forgetUpload: (id: string) => invoke<void>("upload_forget", { id }),
  pendingDownloads: () => invoke<PendingDownload[]>("downloads_pending"),
  saveDownload: (target: string, source: string, targetDir: string) => invoke<string>("download_save", { target, source, targetDir }),
  continueDownload: (id: string) => invoke<string>("download_continue", { id }),
  discardDownload: (id: string, removePart: boolean) => invoke<void>("download_discard", { id, removePart }),
  downloadDir: () => invoke<string>("download_dir"),
  transferPolicy: (policy: TransferPolicy | null = null) => invoke<TransferPolicy>("transfer_policy", { policy }),
  batchRun: (id: string, targets: SavedTarget[], command: string, onEvent: (row: BatchEvent) => void) =>
    invoke<BatchEvent[]>("batch_run", { id, targets, command, events: new Channel<BatchEvent>(onEvent) }),
  inventory: (target: string, elevated: boolean) => invoke<NasInventory>("nas_inventory", { target, elevated }),
  pauseTransfer: (id: string, paused: boolean) => invoke<void>("transfer_pause", {id, paused}),
  cancelTransfer: (id: string) => invoke<void>("transfer_cancel", { id }),

  nasStorage: (target:string, expected:SavedTarget) => invoke<NasStorage>("nas_storage", {target,expected}),
  drives: (target: string, elevated: boolean) => invoke<DriveSnapshot>("nas_drives", { target, elevated }),
  diagnose: (target: string) => invoke<{ checks: Record<string, boolean>; nas: NasStorage; sftp: string }>("diagnose", { target }),
  latency: (id: string) => invoke<number | null>("host_latency", { id }),
  startMonitor: (id: string, target: string, onSample: (sample: Sample) => void) =>
    invoke<void>("monitor_start", { id, target, samples: new Channel<Sample>(onSample) }),
  stopMonitor: (id: string) => invoke<void>("monitor_stop", { id }),
  unlockSudo: (target: string, password: string) => invoke<void>("sudo_unlock", { target, password }),
  processes: (target: string) => invoke<Process[]>("processes_list", { target }),
  killProcess: (target: string, pid: number, force: boolean) => invoke<void>("process_kill", { target, pid, force }),
  services: (target: string) => invoke<Service[]>("services_list", { target }),
  controlService: (target: string, name: string, action: ServiceAction) =>
    invoke<void>("service_action", { target, name, action }),
  serviceLogs: (target: string, name: string) => invoke<string>("service_logs", { target, name }),
  schedules: (target: string) => invoke<Schedules>("schedules_list", { target }),
  saveCrontab: (target: string, expected: string, text: string) =>
    invoke<void>("crontab_save", { target, expected, text }),

  dockerReport: <Q extends DockerReportQuery>(id: string, target: string, query: Q, expected?: SavedTarget) =>
    invoke<DockerReportResult<Q>>("docker_report", { id, target, query, expected }),
  docker: <T = unknown>(target: string, verb: "GET" | "POST" | "DELETE", path: string, body?: unknown, expected?: SavedTarget) =>
    invoke<T>("docker_call", { target, verb, path, body, expected }),
  /** Ends when the reply does, or when `stopMonitor(id)` is called. */
  dockerStream(id: string, target: string, verb: "GET" | "POST", path: string, demultiplex: boolean, onData: (data: Uint8Array) => void, expected?: SavedTarget) {
    const output = new Channel<ArrayBuffer | number[]>((data) => onData(new Uint8Array(data)));
    return invoke<void>("docker_stream", { id, target, verb, path, demultiplex, output, expected });
  },
  readCompose: (target: string, document: ComposeDocument) =>
    invoke<{ text: string; revision: string }>("compose_read", { target, document }),
  composeHistory: (target: string, document: ComposeDocument, revision: string, clear = false) =>
    invoke<{at: number; text: string}[]>("compose_history", {target, document, revision, clear}),
  editCompose: (target: string, document: ComposeDocument, yaml: string, revision: string, save: boolean) =>
    invoke<string>("compose_edit", { target, document, yaml, revision, save }),
  prepareCompose: (target:string, project:string, directory:string, yaml:string, save:boolean, expected?: SavedTarget) =>
    invoke<void>("compose_prepare", {target,project,directory,yaml,save,expected}),
  compose: (target: string, project: { name: string; directory: string; files: string[] }, action: string, expected?: SavedTarget) =>
    invoke<string>("compose_run", { target, project: project.name, directory: project.directory, files: project.files, action, expected }),

  snippets: () => invoke<Snippet[]>("snippets_list"),
  saveSnippet: (snippet: Snippet) => invoke<Snippet>("snippet_save", { snippet }),
  deleteSnippet: (id: string) => invoke<void>("snippet_delete", { id }),
  settings: () => invoke<Record<string, unknown> | null>("settings_get"),
  saveSettings: (value: Record<string, unknown>) => invoke<void>("settings_save", { value }),
  audit: () => invoke<AuditEntry[]>("audit_list"),
  knownHosts: () => invoke<KnownHost[]>("known_hosts_list"),
  forgetHost: (address: string, port: number) => invoke<void>("known_host_forget", { address, port }),
  saveTextFile: (path: string, text: string) => invoke<void>("text_export", { path, text }),

  syncStatus: () => invoke<SyncStatus>("sync_status"),
  syncConfigure: (input: SyncInput) => invoke<void>("sync_configure", { input }),
  syncTest: (input: SyncInput) => invoke<void>("sync_test", { input }),
  syncNow: () => invoke<number>("sync_now"),
  syncExport: (passphrase: string) => invoke<string>("sync_export", { passphrase }),
  syncImport: (text: string, passphrase: string) => invoke<number>("sync_import", { text, passphrase }),
  syncPairingCode: () => invoke<string>("sync_pairing_code"),
  syncPair: (code: string) => invoke<void>("sync_pair", { code }),
  syncDeploy: (target: string, port: number) =>
    invoke<{ url: string; username: string; password: string }>("sync_deploy", { target, port }),

  forwards: (hostId: string) => invoke<Forward[]>("forwards_list", { hostId }),
  saveForward: (forward: Forward) => invoke<Forward>("forward_save", { forward }),
  deleteForward: (id: string) => invoke<void>("forward_delete", { id }),
  /** Resolves when the rule stops. Stop it with `stopMonitor(id)`. */
  startForward: (id: string, onReady: () => void) =>
    invoke<void>("forward_start", { id, ready: new Channel<boolean>(onReady) }),
};

/** Bind every step of a reviewed Docker operation to the same saved endpoint.
 * Never silently downgrade a missing saved host to an unchecked request. */
export function dockerFor(target:string, hosts:Host[]): typeof api.docker {
  const host = hosts.find(h => h.id === target);
  const expected = host && savedTarget(host);
  return async <T,>(id:string, verb:"GET"|"POST"|"DELETE", path:string, body?:unknown) => {
    if (id !== target || (!expected && !target.startsWith("quick:"))) throw Error("configStale");
    return api.docker<T>(id, verb, path, body, expected);
  };
}
