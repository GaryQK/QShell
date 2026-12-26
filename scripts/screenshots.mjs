// Retakes the README screenshots on Windows with the servers in docker/test:
//   sh docker/test/setup.sh && pnpm tauri build && node scripts/screenshots.mjs
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromium } from "playwright-core";

const exe = resolve("src-tauri/target/release/qshell.exe");
const PORT = 19222;
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const docker = (name, script, user = "root") =>
  execFileSync("docker", ["exec", "-u", user, `qshell-test-${name}-1`, "sh", "-c", script], { stdio: "ignore" });

const texts = {
  en: {
    locale: "en", trust: "Trust and connect", files: "Files", settings: "Settings",
    hosts: [["Workstation", 22022, "Development", ["debian"]], ["App server", 22026, "Production", ["systemd", "eu-west"]], ["Container host", 22027, "Production", ["docker"]], ["Bastion", 22025, "Infrastructure", ["gateway"]]],
  },
  zh: {
    locale: "zh-CN", trust: "信任并连接", files: "文件", settings: "设置",
    hosts: [["开发机", 22022, "开发", ["debian"]], ["应用服务器", 22026, "生产环境", ["systemd", "上海"]], ["容器主机", 22027, "生产环境", ["docker"]], ["跳板机", 22025, "基础设施", ["网关"]]],
  },
};

docker("ssh", `cd ~ && rm -rf project && mkdir -p project/src project/docs project/deploy project/tests && cd project
  echo '# Demo' > README.md; printf 'services:\\n  web:\\n    image: nginx:alpine\\n    ports: ["8080:80"]\\n' > compose.yml
  head -c 48211 /dev/zero > app.tar.gz; echo '{}' > package.json; printf '#!/bin/sh\\n' > run.sh; chmod +x run.sh`, "qshell");
docker("ssh-docker", `docker rm -f api worker >/dev/null 2>&1
  docker run -d --name api --health-cmd true --health-interval 2s -p 3000:3000 redis:alpine >/dev/null
  docker run -d --name worker redis:alpine sh -c 'while :; do for i in $(seq 60000); do :; done; sleep 0.2; done' >/dev/null`);

for (const [language, text] of Object.entries(texts)) {
  const out = resolve("docs/images", language);
  mkdirSync(out, { recursive: true });
  const dir = mkdtempSync(join(tmpdir(), "qshell-shots-"));
  const app = spawn(exe, [], {
    env: { ...process.env, QSHELL_DATA_DIR: dir, WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` },
  });
  try {
    let browser;
    while (!browser) {
      await sleep(200);
      browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`).catch(() => undefined);
    }
    const page = browser.contexts()[0].pages()[0];
    page.setDefaultTimeout(20_000);
    const shot = async (name) => {
      await sleep(600);
      await page.screenshot({ path: join(out, `${name}.png`) });
      console.log(language, name);
    };
    const open = (view) => page.locator("nav:visible").getByRole("button", { name: view, exact: true }).click();
    const choose = (name) => page.locator("select:visible").first().selectOption({ label: name });
    const trust = () => page.getByRole("button", { name: text.trust }).click();

    await page.locator("form").first().waitFor();
    await page.evaluate(async ([locale, hosts]) => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      await invoke("settings_save", { value: { locale, autoCheckUpdates: false } });
      for (const [name, port, group, tags] of hosts) {
        await invoke("host_save", { input: { name, address: "127.0.0.1", port, username: "qshell", auth: "password", password: "qshell-test", group, tags, favorite: port === 22026 } });
      }
    }, [text.locale, text.hosts]);
    await page.reload();
    await page.locator("article").first().waitFor();
    await page.mouse.move(700, 820);
    await shot("hosts");

    await page.locator("article", { hasText: text.hosts[0][0] }).locator("button.text-left").first().evaluate((button) => button.click());
    await trust();
    await sleep(2000);
    await page.locator(".xterm-helper-textarea").first().focus();
    // Some load, so that the graphs have a shape.
    await page.keyboard.type("(for i in 1 2 3 4 5 6; do timeout 45 sh -c 'while :; do :; done' & sleep 3; done) >/dev/null 2>&1 &\n");
    await sleep(500);
    await page.keyboard.type("clear; cd project && ls -la --color && cat compose.yml && df -h /\n");
    await sleep(36_000);
    await shot("terminal");

    await open(text.files);
    await choose(text.hosts[0][0]);
    await page.getByRole("button", { name: "project" }).first().click();
    await page.getByText("compose.yml").first().waitFor();
    await shot("files");

    await open("Docker");
    await choose(text.hosts[2][0]);
    await trust();
    await page.getByText("worker", { exact: true }).waitFor();
    await sleep(14_000);
    await shot("docker");

    await open(text.settings);
    await shot("themes");
  } finally {
    app.kill();
    await sleep(1500);
    rmSync(dir, { recursive: true, force: true, maxRetries: 5 });
  }
}
process.exit(0);
