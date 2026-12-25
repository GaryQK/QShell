import { afterEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { creationPlan, replaceSimple } from "./containerPlan";
const base={name:"web",image:"nginx:alpine",ports:"8080:80",env:"",restart:"no"};

afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

it("copies bind to loopback and reject ambiguous ports",()=>{
  expect(creationPlan(base).HostConfig.PortBindings).toEqual({"80/tcp":[{HostIp:"127.0.0.1",HostPort:"8080"}]});
  for (const ports of ["-1:500","70000:8000","2000:0","8080:80\n8080:443"]) expect(()=>creationPlan({...base,ports})).toThrow();
  expect(creationPlan({...base,env:"A=foo"}).Labels["io.qshell.template"]).toBe("custom");
});

const current={Id:"old",Name:"/web",State:{Running:true},Mounts:[],...creationPlan(base)};
const inspect={...current,Image:"v1",Config:{Image:base.image,Labels:current.Labels},HostConfig:{...current.HostConfig,NetworkMode:"bridge"}};
function created(path:string, body:unknown) {
  const config = body as {Labels:Record<string,string>};
  return {...inspect, Name:"/"+path.split("name=")[1], Id:"new", Image:"v2", State:{Running:false}, Config:config};
}
const replace=()=>replaceSimple("nas","old","v1",base.image,"v2");

it("refuses mounted instances or a changed tag before modifying any container",async()=>{
  const docker=vi.spyOn(api,"docker").mockResolvedValueOnce({...inspect,Mounts:[{}]}).mockResolvedValueOnce({Id:"v2"});
  await expect(replace()).rejects.toThrow();
  docker.mockResolvedValueOnce(inspect).mockResolvedValueOnce({Id:"v3"});
  await expect(replace()).rejects.toThrow();
  expect(docker.mock.calls.every(c=>c[1]==="GET")).toBe(true);
});

it("restores the original name and state after failed startup without deleting data",async()=>{
  let candidate: ReturnType<typeof created>;
  const docker=vi.spyOn(api,"docker").mockImplementation(async (_target,verb,path,body)=>{
    if(path==="/containers/old/json") return inspect;
    if(path.startsWith("/images/")) return {Id:"v2"};
    if(path.startsWith("/containers/create?")) {
      candidate = created(path,body);
      return {Id:"new"};
    }
    if(path==="/containers/new/json") return candidate;
    if(path==="/containers/new/start") throw Error("failed start");
    expect(verb).toBe("POST");
    return null;
  });
  await expect(replace()).rejects.toThrow("failed start");
  expect(docker.mock.calls.map(c=>c[2]).slice(-2)).toEqual(["/containers/old/rename?name=web","/containers/old/start"]);
  expect(docker.mock.calls.every(c=>c[1]!=="DELETE")).toBe(true);
});

it("transfers the restart policy only after the candidate is healthy", async () => {
  vi.useFakeTimers();
  const policy = { Name: "always" };
  let candidate: ReturnType<typeof created>;
  let started = false;
  const docker = vi.spyOn(api, "docker").mockImplementation(async (_target, _verb, path, body) => {
    if (path === "/containers/old/json") return { ...inspect, HostConfig: { ...inspect.HostConfig, RestartPolicy: policy } };
    if (path.startsWith("/images/")) return { Id: "v2" };
    if (path.startsWith("/containers/create?")) {
      expect(body).toMatchObject({ HostConfig: { RestartPolicy: { Name: "no" } } });
      candidate = created(path,body);
      expect(candidate.Config.Labels["io.qshell.previous-v1"]).toMatch(/^old:[a-f0-9]{8}:always:0$/);
      return { Id: "new" };
    }
    if (path === "/containers/new/start") started = true;
    if (path === "/containers/new/json") return started ? { State: { Running: true, Health: { Status: "healthy" } } } : candidate;
    return null;
  });
  const result = replace();
  await vi.advanceTimersByTimeAsync(1100);
  await expect(result).resolves.toMatch(/^web-backup-/);
  expect(docker.mock.calls.slice(-2)).toEqual([
    ["nas", "POST", "/containers/new/update", { RestartPolicy: policy }],
    ["nas", "POST", "/containers/old/update", { RestartPolicy: { Name: "no" } }],
  ]);
});
