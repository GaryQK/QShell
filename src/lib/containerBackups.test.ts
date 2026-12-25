import { afterEach, expect, it, vi } from "vitest";
import { api } from "./api";
import type { Container } from "./docker";
import { backupRows, reviewBackup } from "./containerBackups";
import type { ConfigInfo } from "./containerConfig";
import { backupLink, previousLabel } from "./containerPlan";

const service = "web-1", retained = service+"-backup-ab12cd34";
const oldId = "a".repeat(64), liveId = "b".repeat(64);
const labels = {"io.qshell.template":"configured-v1"};
const backup:Container = {Id:oldId, Names:["/"+retained], State:"exited", Status:"Exited (0)",
  Labels:labels, Image:"web:v1", ImageID:"img-1", Ports:[]};
const link = oldId+":ab12cd34:on-failure:4";
const current:Container = {...backup, Id:liveId, Names:["/"+service], State:"running", Status:"Up",
  Labels:{...labels,[previousLabel]:link}, Image:"web:v2", ImageID:"img-2"};
function info(c:Container):ConfigInfo {
  return {Id:c.Id, Name:c.Names[0], Image:c.ImageID!, Config:{Image:c.Image,Labels:c.Labels,Env:["TOKEN=private"]},
    HostConfig:{NetworkMode:"bridge",Privileged:false,AutoRemove:false,PortBindings:{}, RestartPolicy:{Name:c===current?"always":"no"}},
    Mounts:[],State:{Status:c.State,Running:c.State==="running",Paused:false,StartedAt:"T0"}};
}
const selected = {backup,current,linked:true};
const active = () => true;
afterEach(() => { vi.restoreAllMocks(); vi.useRealTimers(); });

it("links only an exact retained predecessor and validates the recorded restart policy", () => {
  const original = info(backup);
  original.HostConfig.RestartPolicy = {Name:"on-failure",MaximumRetryCount:4};
  expect(backupLink(original,"ab12cd34")).toBe(link);
  expect(backupRows([backup,current])).toEqual([selected]);
  for (const label of ["", oldId+":ab12cd35:no:0", liveId+":ab12cd34:no:0", link+":extra",link.replace(":4",":100001"),link.replace("on-failure","always")]) {
    expect(backupRows([backup,{...current, Labels:{...labels,[previousLabel]:label}}])[0].linked).toBe(false);
  }
  expect(backupRows([backup])[0].linked).toBe(false);
  expect(backupRows([{...backup,State:"running"},current])[0].linked).toBe(false);
  expect(backupRows([{...backup,Labels:{}},current])).toEqual([]);
  expect(backupRows([backup,{...current,Labels:{...current.Labels,"com.docker.compose.project":"test"}}])[0].linked).toBe(false);
});

it("refuses ineligible or stale pairs before any write", async () => {
  const docker = vi.spyOn(api,"docker");
  const original = info(backup);
  for (const changed of [{Name:"/other"}, {Image:"moved"}, {Mounts:[{Type:"volume"}]},
    {HostConfig:{...original.HostConfig,Privileged:true}}, {HostConfig:{...original.HostConfig,RestartPolicy:{Name:"always"}}}]) {
    docker.mockResolvedValueOnce(info(current)).mockResolvedValueOnce({...original,...changed});
    await expect(reviewBackup(api.docker,"nas",selected,active)).rejects.toThrow("backupUnavailable");
  }
  expect(docker.mock.calls.every(c=>c[1]==="GET")).toBe(true);
});

it.each(["old","live","host"])("requires a new review after a concurrent change to %s", async change => {
  const docker = vi.spyOn(api,"docker").mockResolvedValueOnce(info(current)).mockResolvedValueOnce(info(backup));
  let enabled = true;
  const plan = await reviewBackup(api.docker,"nas",selected,()=>enabled);
  expect(JSON.stringify(plan)).not.toContain("TOKEN");
  const latest = info(current), old = info(backup);
  if (change==="live") latest.State.StartedAt = "T1";
  if (change==="old") old.Config.Env = ["changed=value"];
  docker.mockResolvedValueOnce(latest).mockResolvedValueOnce(old);
  const op = plan.restore();
  if (change==="host") enabled = false;
  await expect(op).rejects.toThrow("configStale");
  await expect(plan.restore()).rejects.toThrow("configStale");
  expect(docker.mock.calls.every(c=>c[1]==="GET")).toBe(true);
});

function fixture(fail=false) {
  let started = false;
  return vi.spyOn(api,"docker").mockImplementation(async (_target,_verb,path) => {
    if (path === "/containers/"+liveId+"/json") return info(current);
    if (path === "/containers/"+oldId+"/json") return started ? {State:{Running:true,Health:{Status:"healthy"}}} : info(backup);
    if (path === "/containers/"+oldId+"/start") {
      if (fail) throw Error("start failed");
      started = true;
    }
    return null;
  });
}
it("restores the retained instance, then its original policy, preserving the replaced service", async () => {
  vi.useFakeTimers();
  const docker = fixture();
  const plan = await reviewBackup(api.docker,"nas",selected,active);
  expect(plan.policy).toEqual({Name:"on-failure",MaximumRetryCount:4});
  const start = plan.restore();
  await vi.advanceTimersByTimeAsync(1100);
  const name = await start;
  expect(name).toMatch(/^web-1-backup-[a-f0-9]{8}$/);
  expect(docker.mock.calls.slice(0,4).every(c=>c[1]==="GET")).toBe(true);
  expect(docker.mock.calls.filter(c=>c[1]!=="GET").map(c=>c.slice(1))).toEqual([
    ["POST","/containers/"+liveId+"/stop"], ["POST","/containers/"+liveId+"/rename?name="+name],
    ["POST","/containers/"+oldId+"/rename?name="+service],["POST","/containers/"+oldId+"/start"],
    ["POST","/containers/"+oldId+"/update",{RestartPolicy:plan.policy}],
    ["POST","/containers/"+liveId+"/update",{RestartPolicy:{Name:"no"}}],
  ]);
  await expect(plan.restore()).rejects.toThrow("configStale");
});

it("restores both original names and restarts the live service after a failed rollback", async () => {
  const docker = fixture(true);
  const plan = await reviewBackup(api.docker,"nas",selected,active);
  await expect(plan.restore()).rejects.toThrow("start failed");
  expect(docker.mock.calls.slice(-3).map(c=>c[2])).toEqual([
    "/containers/"+oldId+"/rename?name="+retained,"/containers/"+liveId+"/rename?name="+service,"/containers/"+liveId+"/start",
  ]);
  expect(docker.mock.calls.some(c=>c[1]==="DELETE")).toBe(false);
});
