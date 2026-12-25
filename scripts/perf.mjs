// Measures a Windows build against the containers in docker/test:
//   sh docker/test/setup.sh && pnpm perf [path to qshell.exe]
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromium } from "playwright-core";

const exe = resolve(process.argv[2] ?? "src-tauri/target/release/qshell.exe");
const dir = mkdtempSync(join(tmpdir(), "qshell-perf-"));
const PORT = 19222;
const FILES = 5000;
const CONTAINERS = 12;
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const report = (name, value) => console.log(name.padEnd(52), value);
const docker = (name, ...args) => execFileSync("docker", ["exec", `qshell-test-${name}-1`, ...args], { encoding: "utf8" }).trim();

/** CPU seconds and private memory of the app with its WebView processes. */
function usage(pid) {
  const script = `
    $ProgressPreference = 'SilentlyContinue'; $ErrorActionPreference = 'SilentlyContinue'
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId; $ids = @(${pid})
    do { $n = $ids.Count; $ids += @($all | Where-Object { $ids -contains $_.ParentProcessId -and $ids -notcontains $_.ProcessId } | ForEach-Object { $_.ProcessId }) } while ($ids.Count -gt $n)
    $cpu = 0.0; $mem = 0; foreach ($p in Get-Process -Id $ids) { $cpu += $p.TotalProcessorTime.TotalSeconds; $mem += $p.PrivateMemorySize64 }
    "$([int]($cpu * 1000)) $([int]($mem / 1MB))"; exit 0`;
  const out = execFileSync("powershell", ["-NoProfile", "-EncodedCommand", Buffer.from(script, "utf16le").toString("base64")], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  const [ms, mb] = out.trim().split(" ").map(Number);
  return { ms, mb };
}

async function idle(pid, seconds) {
  const from = usage(pid);
  const at = performance.now();
  await sleep(seconds * 1000);
  const to = usage(pid);
  return `${(((to.ms - from.ms) / (performance.now() - at)) * 100).toFixed(1)}% of one core, ${to.mb} MB`;
}

async function start() {
  const at = performance.now();
  const app = spawn(exe, [], {
    env: { ...process.env, QSHELL_DATA_DIR: dir, WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` },
  });
  let browser;
  while (!browser) {
    await sleep(50);
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`).catch(() => undefined);
  }
  const page = browser.contexts()[0].pages()[0];
  page.setDefaultTimeout(30_000);
  await page.locator("form").first().waitFor();
  return { app, page, ms: Math.round(performance.now() - at) };
}

const paint = (page) => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));

docker("ssh", "su", "qshell", "-c", `mkdir -p ~/many && cd ~/many && seq -f 'file-%05g.txt' 1 ${FILES} | xargs touch`);
docker("ssh-nas", "sh", "-c", `PATH=$PATH:/usr/local/bin; for i in $(seq 1 ${CONTAINERS}); do docker start perf-$i >/dev/null 2>&1 || docker run -d --name perf-$i redis:alpine sleep 100000 >/dev/null; done`);

let { app, page } = await start();
try {
  await page.evaluate(async () => {
    const invoke = window.__TAURI_INTERNALS__.invoke;
    await invoke("settings_save", { value: { locale: "en" } });
    for (const [name, port] of [["main", 22022], ["nas", 22029]]) {
      await invoke("host_save", { input: { name, address: "127.0.0.1", port, username: "qshell", auth: "password", password: "qshell-test" } });
    }
  });
  const times = [];
  for (let i = 0; i < 4; i++) {
    app.kill();
    await sleep(1500);
    const next = await start();
    ({ app, page } = next);
    times.push(next.ms);
  }
  report("start until usable (ms)", times.join(" "));
  report("idle, not connected", await idle(app.pid, 15));

  const open = (view) => page.locator("nav:visible").getByRole("button", { name: view, exact: true }).click();
  const choose = (name) => page.locator("select:visible").first().selectOption({ label: name });
  const trust = () => page.getByRole("button", { name: "Trust and connect" }).click();

  await open("Docker");
  await choose("nas");
  await trust();
  const shown = performance.now();
  await page.getByText(`perf-${CONTAINERS}`, { exact: true }).waitFor();
  report("NAS: Docker page after login (ms)", Math.round(performance.now() - shown));
  await sleep(12_000);
  // Process ids count up, so their difference is the number of processes started.
  const pid = () => Number(docker("ssh-nas", "sh", "-c", "echo $$"));
  const before = pid();
  report(`NAS: Docker page idle, ${CONTAINERS}+ containers`, await idle(app.pid, 30));
  report("NAS: processes started in those 30 s", pid() - before - 1);

  await open("Files");
  await choose("main");
  await trust();
  await page.getByRole("button", { name: "many" }).first().waitFor();
  const clicked = performance.now();
  await page.getByRole("button", { name: "many" }).first().click();
  await page.getByText("file-00001.txt").first().waitFor();
  await paint(page);
  report(`open a folder with ${FILES} files (ms)`, Math.round(performance.now() - clicked));
  report("page elements with it open", await page.evaluate(() => document.querySelectorAll("*").length));
  const all = await page.evaluate(async () => {
    const at = performance.now();
    [...document.querySelectorAll('thead input[type="checkbox"]')].find((e) => e.offsetParent).click();
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    return Math.round(performance.now() - at);
  });
  report("select all files (ms)", all);
  await open("Terminal");
  await sleep(3000);
  report("memory after leaving that folder", `${usage(app.pid).mb} MB`);
} finally {
  app.kill();
  await sleep(1500);
  rmSync(dir, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(0);
