import { afterEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { applyConfig, configDraft, configPlan, type ConfigInfo } from "./containerConfig";

const info:ConfigInfo = {
  Id:"old", Name:"/web", Image:"sha256:local", Mounts:[],
  State:{ Running:true, Paused:false, Status:"running", StartedAt:"T0" },
  Config:{ Image:"web:1", Hostname:"old", Labels:{"io.qshell.template":"custom"},
    Env:["TOKEN=private", "MODE=dev", "EXTRA=yes"], ExposedPorts:{"80/tcp":{}, "443/tcp":{}} },
  HostConfig:{ AutoRemove:false, Privileged:false, NetworkMode:"default", RestartPolicy:{Name:"always"},
    LogConfig:{Type:"local"}, PortBindings:{"80/tcp":[{HostIp:"127.0.0.1",HostPort:"8080"}]} },
  NetworkSettings:{ Networks:{ bridge:{} } },
};
const { form } = configDraft(info);
const edit = { ...form, env:"MODE=release\n-EXTRA", ports:" 09000:90 ", mounts:"/volume1/app:/data", restart:"unless-stopped" };
const ready = () => true;
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

it("applies only the policy in place, retaining other settings even for complex containers", async () => {
  const current = { ...info, Mounts:[{Type:"volume"}] };
  const docker = vi.spyOn(api, "docker").mockResolvedValueOnce(current).mockResolvedValue(null);
  await applyConfig(api.docker, "nas", current, { ...configDraft(current).form, restart:"on-failure", retries:3 }, ready);
  expect(docker.mock.calls).toEqual([
    ["nas","GET","/containers/old/json"],
    ["nas","POST","/containers/old/update",{RestartPolicy:{Name:"on-failure",MaximumRetryCount:3}}],
  ]);
});

it("keeps existing secrets out of previews, preserves unrelated settings, and builds a stopped loopback candidate", () => {
  const { body, changes } = configPlan(info, edit);
  expect(JSON.stringify(changes)).not.toMatch(/private|dev|release|yes/);
  expect(changes).toContainEqual({key:"configEnv",old:"",next:"+ MODE, − EXTRA"});
  expect(body?.Env).toEqual(["TOKEN=private","MODE=release"]);
  expect(body?.Hostname).toBeUndefined();
  expect(body?.ExposedPorts).toEqual({"443/tcp":{},"90/tcp":{}});
  expect(body?.HostConfig).toMatchObject({ NetworkMode:"bridge", RestartPolicy:{Name:"no"}, LogConfig:{Type:"local"},
    PortBindings:{"90/tcp":[{HostIp:"127.0.0.1",HostPort:"9000"}]},
    Mounts:[{Type:"bind",Source:"/volume1/app",Target:"/data",ReadOnly:true}],
  });
  expect(configPlan(info,{...form,ports:"",network:"none"}).body?.HostConfig.NetworkMode).toBe("none");
});

it("does not turn formatting or unchanged values into an unnecessary rebuild", () => {
  expect(() => configPlan(info,{...form,ports:" 08080:080\n",env:"MODE=dev"})).toThrow("configNoChange");
  expect(configPlan(info,{...form,ports:" 8080:80\n",restart:"no"}).body).toBeNull();
});

it("validates mount roots, TCP mappings, retry counts and environment edits", () => {
  for (const mounts of ["/etc:/data","/srv/../root:/x","/srv/app:/","/srv/app:/x:rw","/mnt/app.sock:/x","/mnt/a:/x\n/mnt/b:/x"]) {
    expect(() => configPlan(info,{...form,mounts})).toThrow("configMountError");
  }
  for (const env of ["NAME","-ABSENT","X=a\nX=b","-MODE\nMODE=t","A=a\0b"]) expect(() => configPlan(info,{...form,env})).toThrow("configEnvError");
  for (const ports of ["0:2","70000:1","80:1\n80:2","127.0.0.1:80:80"]) expect(() => configPlan(info,{...form,ports})).toThrow("configPortError");
  for (const retries of [-1,3.5,100001]) expect(() => configPlan(info,{...form,restart:"on-failure",retries})).toThrow("configPolicyError");
  expect(() => configPlan(info,{...form,network:"none"})).toThrow("configOfflinePorts");
});

it("refuses managed containers and denies recreation for non-template or complex instances", () => {
  for (const label of ["com.docker.compose.project", "com.docker.swarm.service.id"]) {
    expect(() => configDraft({...info,Config:{...info.Config,Labels:{[label]:"demo"}}})).toThrow("configUnsupported");
  }
  for (const extra of [{Privileged:true},{Runtime:"custom"},{Memory:1024},{IpcMode:"host"},{Sysctls:{a:"b"}},
    {PortBindings:{"80/tcp":[{HostIp:"0.0.0.0",HostPort:"8080"}]}}]) {
    const complex = {...info,HostConfig:{...info.HostConfig,...extra}};
    expect(configDraft(complex).advanced).toBe(false);
    expect(() => configPlan(complex,edit)).toThrow("configUnsupported");
  }
  expect(configDraft({...info,Config:{...info.Config,Labels:{}}}).advanced).toBe(false);
  expect(configDraft({...info,NetworkSettings:{Networks:{bridge:{},other:{}}}}).advanced).toBe(false);
});

it("checks the reviewed snapshot, active host, local tag and image defaults before creating", async () => {
  const docker = vi.spyOn(api,"docker");
  docker.mockResolvedValueOnce({...info,State:{...info.State,StartedAt:"T1"}}).mockResolvedValueOnce(info);
  await expect(applyConfig(api.docker,"nas",info,edit,ready)).rejects.toThrow("configStale");
  await expect(applyConfig(api.docker,"nas",info,edit,()=>false)).rejects.toThrow("configStale");
  for (const image of [{Id:"other"},{Id:info.Image,Config:{Volumes:{"/data":{}}}},{Id:info.Image,Config:{Env:["EXTRA=x"]}}]) {
    docker.mockResolvedValueOnce(info).mockResolvedValueOnce(image);
    await expect(applyConfig(api.docker,"nas",info,edit,ready)).rejects.toThrow(/configStale|configImageEnv/);
  }
  expect(docker.mock.calls.every(c=>c[1]==="GET")).toBe(true);
});

function engine(mode:"changed"|"bad"|"success"|"failure") {
  let candidate:ConfigInfo;
  let running = false;
  return vi.spyOn(api,"docker").mockImplementation(async (_target, _verb, path, data) => {
    if (path === "/containers/old/json") return candidate && mode === "changed" ? {...info,Name:"/other"} : info;
    if (path.startsWith("/images/")) return {Id:info.Image};
    if (path.startsWith("/containers/create?")) {
      const {HostConfig,...Config} = data as NonNullable<ReturnType<typeof configPlan>["body"]>;
      candidate = {...info,Id:"new",Name:"/"+path.split("name=")[1],Config,HostConfig,
        State:{Running:false,Paused:false},Mounts:HostConfig.Mounts.map(m => ({...m,Destination:m.Target,RW:mode==="bad"}))};
      return {Id:"new"};
    }
    if (path === "/containers/new/json") return running ? {State:{Running:true,Health:{Status:"healthy"}}} : candidate;
    if (path === "/containers/new/start") {
      if (mode === "failure") throw Error("port in use");
      running = true;
    }
    return null;
  });
}
it.each(["bad","changed"] as const)("never stops the original on a %s pre-switch inspection", async mode => {
  const docker = engine(mode);
  await expect(applyConfig(api.docker,"nas",info,edit,ready)).rejects.toThrow(mode === "bad" ? "configCandidate" : "configStale");
  expect(docker.mock.calls.filter(c=>c[1]!=="GET").map(c=>c[2])).toEqual([expect.stringContaining("/containers/create?")]);
});

it("switches only after verification and transfers restart policy after startup", async () => {
  vi.useFakeTimers();
  const docker = engine("success");
  const pending = applyConfig(api.docker,"nas",info,edit,ready);
  await vi.advanceTimersByTimeAsync(1200);
  await expect(pending).resolves.toMatch(/^web-backup-/);
  expect(docker.mock.calls.slice(-2)).toEqual([
    ["nas","POST","/containers/new/update",{RestartPolicy:{Name:"unless-stopped",MaximumRetryCount:0}}],
    ["nas","POST","/containers/old/update",{RestartPolicy:{Name:"no"}}],
  ]);
});

it("restores the old instance on failed candidate startup and never deletes either", async () => {
  const docker = engine("failure");
  await expect(applyConfig(api.docker,"nas",info,edit,ready)).rejects.toThrow("port in use");
  expect(docker.mock.calls.slice(-2).map(c=>c[2])).toEqual(["/containers/old/rename?name=web","/containers/old/start"]);
  expect(docker.mock.calls.some(c=>c[1]==="DELETE")).toBe(false);
});
