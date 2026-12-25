// @vitest-environment happy-dom
import { createPinia } from "pinia";
import { createApp, nextTick, type App } from "vue";
import { afterEach, expect, it, vi } from "vitest";
import { i18n } from "@/i18n";
import { api, type Host } from "@/lib/api";
import { useDataStore } from "@/stores/data";
import { useToastStore } from "@/stores/toasts";
import { previousLabel } from "@/lib/containerPlan";
import { useUiStore } from "@/stores/ui";
import DockerView from "./DockerView.vue";

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { t } = i18n.global;
let app: App;
const button = (text: string) => [...document.querySelectorAll("button")].find(b => b.textContent?.trim() === text);
const icon = (key: string) => document.querySelector<HTMLButtonElement>('button[title="'+t(key)+'"]');
const dialog = () => document.querySelector('[role="dialog"]');
const hash = "sha256:"+"a".repeat(64), other = "sha256:"+"b".repeat(64);
function choose(host: string) {
  const select = document.querySelector("select")!;
  select.value = host;
  select.dispatchEvent(new Event("change"));
}
async function mount(registry = async () => other, tags = ["nginx"], standalone = false) {
  const pinia = createPinia();
  const data = useDataStore(pinia);
  data.vault = { mode: "password", unlocked: true };
  data.hosts = ["a", "b"].map(id => ({ id, name: id, username: "user", address: id+".test", port: 22 } as Host));
  const ui = useUiStore(pinia);
  ui.view = "docker";
  const Labels = standalone ? { "io.qshell.template":"custom" } : { "com.docker.compose.project": "shop", "com.docker.compose.service": "gateway",
    "com.docker.compose.project.working_dir": "/app", "com.docker.compose.project.config_files": "/app/compose.yml" };
  const docker = vi.spyOn(api, "docker").mockImplementation(async (_host, _method, path) => {
    if (path.startsWith("/containers/json")) return tags.map((Image, i) => ({ Id: i ? "replica"+i : "abc", Names: [i ? "/web"+i : "/web"], Image, ImageID: "running-id", State: "exited", Status: "Exited (0)", Ports: [], Labels }));
    if (path === "/containers/abc/json") return { Id: "abc", Name: "/web", Config: { Image: "nginx", Labels, Env:["TOKEN=original-secret"] }, Image: "running-id",
      Mounts: [], State: { Running:true, Paused:false }, HostConfig: { NetworkMode:"bridge", RestartPolicy:{Name:"no"} } };
    if (path === "/images/json?digests=1") return [{ Id: "running-id", RepoTags: null, RepoDigests: ["nginx@"+other] }, { Id: "local-id", RepoTags: ["nginx:latest"], RepoDigests: ["nginx@"+hash] }];
    if (path === "/volumes") return { Volumes: [] };
    if (path.startsWith("/distribution/")) return registry();
    return [];
  });
  const streams = vi.spyOn(api, "dockerStream").mockImplementation(async (_id, _host, method, _path, _demux, send) => {
    if (method === "POST") send(new TextEncoder().encode('{"status":"ok"}\n'));
  });
  const compose = vi.spyOn(api, "compose").mockResolvedValue("");
  vi.spyOn(api, "stopMonitor").mockResolvedValue(undefined);
  app = createApp(DockerView);
  app.use(pinia).use(i18n).mount(document.body.appendChild(document.createElement("main")));
  choose("a");
  await vi.waitFor(() => expect(icon("pro.checkImage")).toBeTruthy());
  return { data, ui, docker, compose, streams };
}
afterEach(() => { app.unmount(); document.body.replaceChildren(); vi.restoreAllMocks(); });

it("compares local IDs, checks registry only on request and requires independent pull confirmation", async () => {
  const { docker, streams } = await mount();
  icon("pro.checkImage")!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.imageChanged")));
  expect(docker.mock.calls.some(c => c[2].startsWith("/distribution/"))).toBe(false);
  button(t("pro.registryCheck"))!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.digestDiffers")));
  expect(dialog()?.textContent).toContain(t("pro.digestMatches"));
  expect(docker).toHaveBeenCalledWith("a", "GET", "/distribution/docker.io/library/nginx:latest/json");
  expect(docker.mock.calls.every(c => c[1] === "GET")).toBe(true);
  expect(button(t("pro.rebuild"))).toBeUndefined();
  button(t("docker.pull"))!.click();
  await nextTick();
  expect(streams.mock.calls.every(c => c[2] === "GET")).toBe(true);
  button(t("pro.confirmPull"))!.click();
  await vi.waitFor(() => expect(streams.mock.calls.filter(c => c[2] === "POST")).toHaveLength(1));
  expect(dialog()?.textContent).not.toContain(t("pro.digestDiffers"));
});

it("shows an unavailable registry as unknown without falling back to pull", async () => {
  const { streams } = await mount(async () => { throw Error("denied"); });
  icon("pro.checkImage")!.click();
  await vi.waitFor(() => expect(button(t("pro.registryCheck"))).toBeTruthy());
  button(t("pro.registryCheck"))!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.registryFailed")));
  expect(dialog()?.textContent).not.toContain(t("pro.digestMatches"));
  expect(streams.mock.calls.every(c => c[2] === "GET")).toBe(true);
});

it("finds a project by service and opens only the selected replica's log stream", async () => {
  const { compose, streams } = await mount();
  button(t("docker.compose"))!.click();
  await nextTick();
  const input = document.querySelector<HTMLInputElement>('input[aria-label="'+t("ops.filter")+'"]')!;
  for (const value of ["not-found", "GATEWAY"]) {
    input.value = value;
    input.dispatchEvent(new Event("input"));
    await nextTick();
    expect(!!icon("ops.logs")).toBe(value === "GATEWAY");
  }
  vi.spyOn(api, "dockerReport").mockResolvedValue(false);
  icon("ops.logs")!.click();
  await vi.waitFor(() => expect(streams.mock.calls.some(c => c[2] === "GET" && c[3].startsWith("/containers/abc/logs?"))).toBe(true));
  expect(compose).not.toHaveBeenCalled();
});

it("discards late registry responses across host changes", async () => {
  let finish!: (digest: string) => void;
  const { docker } = await mount(() => new Promise<string>(resolve => { finish = resolve; }));
  icon("pro.checkImage")!.click();
  await vi.waitFor(() => expect(button(t("pro.registryCheck"))).toBeTruthy());
  button(t("pro.registryCheck"))!.click();
  choose("b");
  await vi.waitFor(() => expect(docker.mock.calls.some(c => c[0] === "b")).toBe(true));
  finish(other);
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(document.body.textContent).not.toContain(other);
});

it("reviews the actual host, config and service before applying a project update", async () => {
  const { compose, ui } = await mount();
  button(t("docker.compose"))!.click();
  await nextTick();
  button(t("docker.update"))!.click();
  const label = t("pro.confirmProject", { action: t("docker.update") });
  await vi.waitFor(() => expect(button(label)).toBeTruthy());
  expect(dialog()?.textContent).toContain("user@a.test:22");
  expect(dialog()?.textContent).toContain("/app/compose.yml");
  expect(dialog()?.textContent).toContain("gateway");
  expect(compose).not.toHaveBeenCalled();
  button(label)!.click();
  await vi.waitFor(() => expect(ui.jobs).toBe(0));
  expect(compose).toHaveBeenCalledExactlyOnceWith("a", expect.objectContaining({name: "shop"}), "update", expect.objectContaining({address: "a.test"}));
});

it("does not retry a confirmed action when the vault locks during a sudo prompt", async () => {
  const { compose, data, ui } = await mount();
  const { useSudoStore } = await import("@/stores/sudo");
  const sudo = useSudoStore();
  compose.mockRejectedValueOnce({ code: "needs_sudo", message: "" });
  button(t("docker.compose"))!.click();
  await nextTick();
  button(t("docker.restart"))!.click();
  const label = t("pro.confirmProject", { action: t("docker.restart") });
  await vi.waitFor(() => expect(button(label)).toBeTruthy());
  button(label)!.click();
  await vi.waitFor(() => expect(sudo.request).toBeTruthy());
  data.vault!.unlocked = false;
  await nextTick();
  sudo.finish(true);
  await vi.waitFor(() => expect(ui.jobs).toBe(0));
  expect(compose).toHaveBeenCalledTimes(1);
});

async function review() {
  button(t("pro.batchImages"))!.click();
  await vi.waitFor(() => expect(button(t("pro.selectVisible"))).toBeTruthy());
  expect(button(t("pro.reviewTags"))!.disabled).toBe(true);
  button(t("pro.selectVisible"))!.click();
  await nextTick();
  button(t("pro.reviewTags"))!.click();
  await nextTick();
}

it("deduplicates only after explicit review and never pulls on query failure", async () => {
  const { docker, streams } = await mount(undefined, ["nginx", "nginx:latest", "private.test/a:v1", "pinned@"+other]);
  const report = vi.spyOn(api,"dockerReport").mockResolvedValueOnce(hash).mockRejectedValueOnce(Error("denied"));
  await review();
  expect(report).not.toHaveBeenCalled();
  expect(dialog()?.textContent).toContain("private.test/a:v1");
  expect(dialog()?.textContent).not.toContain("pinned@");
  button(t("pro.registryCheck"))!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.registryFailed")));
  expect(report.mock.calls.map(c => c[2])).toEqual([{kind:"digest",reference:"docker.io/library/nginx:latest"}, {kind:"digest",reference:"private.test/a:v1"}]);
  expect(dialog()?.textContent).toContain(t("pro.batch_digestDiffers") + " · 2");
  button(t("pro.retryImageChecks"))!.click();
  await nextTick();
  expect(report).toHaveBeenCalledTimes(2);
  expect(dialog()?.textContent).not.toContain("docker.io/library/nginx:latest");
  expect(dialog()?.textContent).toContain("private.test/a:v1");
  expect(button(t("pro.registryCheck"))).toBeTruthy();
  expect(docker.mock.calls.every(c => c[1] === "GET")).toBe(true);
  expect(streams.mock.calls.every(c => c[2] === "GET")).toBe(true);
});

it("cancels both active queries, skips the queue and ignores late results", async () => {
  await mount(undefined, ["web", "proxy", "redis"]);
  let finish!: (v:string) => void;
  const reading = new Promise<string>(resolve => { finish = resolve; });
  const report = vi.spyOn(api,"dockerReport").mockReturnValue(reading);
  await review();
  button(t("pro.registryCheck"))!.click();
  await nextTick();
  expect(report).toHaveBeenCalledTimes(2);
  button(t("common.cancel"))!.click();
  for (const [id] of report.mock.calls) expect(api.stopMonitor).toHaveBeenCalledWith(id);
  finish(hash);
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.batchStopped") + " 0/3"));
  expect(report).toHaveBeenCalledTimes(2);
});

it("invalidates an outstanding registry review when the engine inventory changes", async () => {
  const tags = ["web"];
  await mount(undefined, tags);
  const report = vi.spyOn(api,"dockerReport");
  await review();
  tags.push("replacement");
  icon("files.refresh")!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.inventoryChanged")));
  expect(button(t("pro.registryCheck"))).toBeUndefined();
  expect(report).not.toHaveBeenCalled();
});

it("shows read-only storage candidates with unknown sizes and unavailable categories", async () => {
  const { docker } = await mount();
  const report = vi.spyOn(api, "dockerReport").mockResolvedValue({
    images: {total:4, uncertain:0, rows:[{id:"old", label:"app:old", bytes:2048}]},
    volumes: {total:3, uncertain:1, rows:[{id:"database",label:"database",bytes:null}]},
  });
  button(t("pro.storagePreview"))!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("app:old"));
  expect(report).toHaveBeenCalledExactlyOnceWith(expect.stringMatching(/^docker-report:/), "a", {kind:"usage"}, expect.objectContaining({address:"a.test"}));
  expect(dialog()?.textContent).toContain("2.0 KB");
  expect(dialog()?.textContent).toContain(t("pro.usageUnavailable"));
  dialog()!.querySelector<HTMLButtonElement>('button[aria-label="'+t('pro.usage_volumes')+'"]')!.click();
  await nextTick();
  expect(dialog()?.textContent).toContain("database");
  expect(dialog()?.textContent).toContain(t("pro.usageHint_volumes"));
  expect(dialog()?.textContent).toContain(t("pro.usageOmitted", {unknown:1,size:1}));
  expect(dialog()?.textContent).not.toContain("0 B");
  expect(docker.mock.calls.every(c => c[1] === "GET")).toBe(true);
});

it("stops a storage read on switching host and drops its late reply", async () => {
  await mount();
  let finish!: (data: {}) => void;
  const report = vi.spyOn(api, "dockerReport").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  button(t("pro.storagePreview"))!.click();
  await vi.waitFor(() => expect(report).toHaveBeenCalledTimes(1));
  choose("b");
  await vi.waitFor(() => expect(api.stopMonitor).toHaveBeenCalledWith(report.mock.calls[0][0]));
  finish({images:{total:1,uncertain:0,rows:[{id:"old-host",label:null,bytes:1}]}});
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(document.body.textContent).not.toContain("old-host");
});

it("reviews a policy change before sending a snapshot-bound update without restart", async () => {
  const { docker, ui } = await mount(undefined, undefined, true);
  icon("pro.configEdit")!.click();
  await vi.waitFor(() => expect(button(t("pro.configPreview"))).toBeTruthy());
  expect(dialog()?.textContent).toContain("user@a.test:22");
  expect(dialog()?.textContent).toContain("TOKEN");
  expect(dialog()?.innerHTML).not.toContain("original-secret");
  const select = dialog()!.querySelector("select")!;
  select.value = "always";
  select.dispatchEvent(new Event("change"));
  button(t("pro.configPreview"))!.click();
  await nextTick();
  expect(dialog()?.textContent).toContain(t("pro.configInPlace"));
  expect(docker.mock.calls.every(c => c[1] === "GET")).toBe(true);
  button(t("pro.configApply"))!.click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(docker.mock.calls.filter(c=>c[1]!=="GET")).toEqual([[
    "a","POST","/containers/abc/update",{RestartPolicy:{Name:"always",MaximumRetryCount:0}},expect.objectContaining({id:"a", address:"a.test"}),
  ]]);
  expect(ui.jobs).toBe(0);
});

it("shows only changed variable names on recreation review and discards the draft on lock", async () => {
  const { docker, data } = await mount(undefined, undefined, true);
  icon("pro.configEdit")!.click();
  await vi.waitFor(() => expect(button(t("pro.configPreview"))).toBeTruthy());
  const input = dialog()!.querySelector<HTMLTextAreaElement>('textarea[autocomplete="off"]')!;
  expect(input.value).toBe("");
  input.value = "TOKEN=new-secret";
  input.dispatchEvent(new Event("input"));
  button(t("pro.configPreview"))!.click();
  await nextTick();
  expect(dialog()?.textContent).toContain(t("pro.configRisk"));
  expect(dialog()?.textContent).toContain("+ TOKEN");
  expect(dialog()?.innerHTML).not.toContain("secret");
  data.vault!.unlocked = false;
  await nextTick();
  data.vault!.unlocked = true;
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(docker.mock.calls.every(c => c[1] === "GET")).toBe(true);
});

it("redirects managed instances to project configuration without standalone edits", async () => {
  const { docker } = await mount();
  icon("pro.configEdit")!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.configManaged")));
  expect(button(t("pro.configPreview"))).toBeUndefined();
  expect(docker.mock.calls.every(c=>c[1]==="GET")).toBe(true);
});

async function reviewPolicy() {
  const { docker, ui } = await mount(undefined, undefined, true);
  icon("pro.configEdit")!.click();
  await vi.waitFor(() => expect(button(t("pro.configPreview"))).toBeTruthy());
  const select = dialog()!.querySelector("select")!;
  select.value = "always";
  select.dispatchEvent(new Event("change"));
  button(t("pro.configPreview"))!.click();
  await nextTick();
  const index = docker.mock.calls.findIndex(c=>c[2]==="/containers/abc/json");
  return { docker, ui, inspected: await docker.mock.results[index].value };
}

it("does not post the reviewed update if the host changes during the final inspection", async () => {
  const { docker, ui, inspected } = await reviewPolicy();
  let finish!: () => void;
  docker.mockImplementationOnce(() => new Promise(resolve => { finish = () => resolve(inspected); }));
  button(t("pro.configApply"))!.click();
  expect(ui.jobs).toBe(1);
  choose("b");
  await vi.waitFor(() => expect(dialog()).toBeNull());
  finish();
  await vi.waitFor(() => expect(ui.jobs).toBe(0));
  expect(docker.mock.calls.every(c=>c[1]==="GET")).toBe(true);
});

it("never echoes engine diagnostics containing environment values or replays a failed write", async () => {
  const { docker, ui, inspected } = await reviewPolicy();
  docker.mockResolvedValueOnce(inspected).mockRejectedValueOnce(Error("TOKEN=private-value"));
  button(t("pro.configApply"))!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.inspectState")));
  expect(dialog()?.textContent).not.toContain("private-value");
  expect(button(t("pro.configApply"))).toBeUndefined();
  expect(docker.mock.calls.filter(c=>c[1]==="POST")).toHaveLength(1);
  expect(ui.jobs).toBe(0);
});

it("filters current issues and alerts only on new health transitions while unmuted", async () => {
  const { docker } = await mount();
  const toast = useToastStore();
  const service = {Id:"abc",Names:["/web"],State:"running",Status:"Up (unhealthy)",Labels:{},Image:"web:1",Ports:[]};
  const other = {...service,Id:"second",Names:["/worker"],Status:"Up (healthy)"};
  async function sample(status:string) {
    const calls = docker.mock.calls.length;
    docker.mockResolvedValueOnce([{...service,Status:status},other]);
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.waitFor(() => expect(docker.mock.calls.length).toBe(calls+1));
    await nextTick();
  }
  await sample(service.Status);
  await vi.waitFor(() => expect(toast.items).toHaveLength(1));
  expect(toast.items[0].text).toBe(t("pro.healthRaised",{count:1}));
  button(t("pro.healthIssues")+" · 1")!.click();
  await nextTick();
  expect(document.querySelectorAll("article")).toHaveLength(1);
  expect(document.querySelector("article")?.textContent).toContain(t("pro.health_unhealthy"));
  await sample(service.Status);
  expect(toast.items).toHaveLength(1);
  await sample(other.Status);
  await vi.waitFor(() => expect(document.body.textContent).toContain(t("pro.healthEmpty")));
  expect(toast.items[1].kind).toBe("success");
  button(t("pro.healthNotices"))!.click();
  await sample(service.Status);
  expect(toast.items).toHaveLength(2);
  expect(button(t("pro.healthMuted"))).toBeTruthy();
});

it("keeps legacy backups read only and rechecks both linked IDs before rollback", async () => {
  const { docker, ui } = await mount();
  const id = "1".repeat(64), oldId = "2".repeat(64);
  const labels = {"io.qshell.template":"simple-v1"};
  const old = {Id:oldId,Names:["/web-backup-aabbccdd"],State:"exited",Status:"Exited (0)",Image:"web:1",ImageID:"img1",Labels:labels,Ports:[]};
  const legacy = {...old,Id:"3".repeat(64),Names:["/web-backup-12345678"]};
  const live = {...old,Id:id,Names:["/web"],Image:"web:2",ImageID:"img2",Labels:{...labels,[previousLabel]:oldId+":aabbccdd:always:0"}};
  docker.mockResolvedValueOnce([legacy,old,live]);
  document.dispatchEvent(new Event("visibilitychange"));
  await vi.waitFor(() => expect(document.querySelectorAll("article")).toHaveLength(3));
  button(t("pro.backups"))!.click();
  await vi.waitFor(() => expect(button(t("pro.backupReview"))).toBeTruthy());
  expect(dialog()?.textContent).toContain(t("pro.backupReadOnly"));
  const inspect = (c:typeof old) => ({Id:c.Id,Name:c.Names[0],Image:c.ImageID,State:{Status:c.State,Running:false},
    Config:{Image:c.Image,Labels:c.Labels,Env:["KEY=private"]},HostConfig:{NetworkMode:"bridge",RestartPolicy:{Name:"no"}},Mounts:[]});
  docker.mockResolvedValueOnce(inspect(live)).mockResolvedValueOnce(inspect(old));
  button(t("pro.backupReview"))!.click();
  await vi.waitFor(() => expect(button(t("pro.backupConfirm"))).toBeTruthy());
  expect(dialog()?.textContent).toContain("user@a.test:22");
  expect(dialog()?.textContent).toContain(id);
  expect(dialog()?.textContent).toContain(oldId);
  expect(dialog()?.textContent).not.toContain("private");
  docker.mockResolvedValueOnce(inspect(live)).mockResolvedValueOnce({...inspect(old),Name:"/different"});
  button(t("pro.backupConfirm"))!.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(t("pro.backupChanged")));
  expect(docker.mock.calls.every(c=>c[1]==="GET")).toBe(true);
  const calls = docker.mock.calls.filter(c=>c[2].endsWith("/json") && c[2].startsWith("/containers/"));
  expect(calls).toHaveLength(4);
  expect(calls.every(c=>c[4]?.address==="a.test")).toBe(true);
  expect(ui.jobs).toBe(0);
});
