import { api } from "./api";

export interface Template { name:string; image:string; ports:string; env:string; restart:string }
export function creationPlan(input:Template) {
  const exposed:Record<string,object> = {};
  const bindings:Record<string,{ HostIp:string; HostPort:string }[]> = {};
  const used = new Set<number>();
  if (!/^[a-z0-9][a-z0-9_.-]*$/i.test(input.name) || !input.image.trim()) throw Error("Invalid container name or image");
  for (const line of input.ports.split(/\r?\n/).map(s=>s.trim()).filter(Boolean)) {
    const pair=/^(\d{1,5}):(\d{1,5})$/.exec(line);
    if (!pair || pair.slice(1).some(n=>+n<1 || +n>65535) || used.has(+pair[1])) throw Error("Invalid or duplicate TCP mapping: "+line);
    used.add(+pair[1]);
    const port = Number(pair[2])+"/tcp";
    exposed[port]={};
    (bindings[port]??=[]).push({HostIp:"127.0.0.1",HostPort:String(+pair[1])});
  }
  const env=input.env.split(/\r?\n/).filter(Boolean);
  if (env.some(line=>!/^[A-Za-z_][A-Za-z0-9_]*=/.test(line))) throw Error("Expected KEY=value");
  return { Image:input.image.trim(), Env:env, ExposedPorts:exposed,
    Labels: {"io.qshell.template":env.length ? "custom" : "simple-v1"},
    HostConfig:{PortBindings:bindings,RestartPolicy:{Name:input.restart}} };
}

export interface Inspection {
  Id:string; Image:string; Name:string; Mounts:unknown[];
  State:{ Running:boolean; Paused:boolean; Health?:{Status:string} };
  Config:{ Image:string; Labels: Record<string,string>; ExposedPorts?:object };
  HostConfig:{ NetworkMode:string; AutoRemove:boolean; Privileged:boolean; RestartPolicy:RestartPolicy; PortBindings:object };
}
// Docker labels cannot be changed on a retained instance. The successor records
// the exact predecessor and its policy before the switch disables auto-restart.
export const previousLabel = "io.qshell.previous-v1";
export function backupLink(before:Inspection, suffix:string) {
  const policy = before.HostConfig.RestartPolicy;
  return [before.Id, suffix, policy.Name || "no", policy.MaximumRetryCount ?? 0].join(":");
}

export function simpleContainer(info:Inspection) {
  return info.Config.Labels?.["io.qshell.template"] === "simple-v1" && !info.Config.Labels?.["com.docker.compose.project"] &&
    !info.Config.Labels?.["com.docker.swarm.service.id"] && !/-backup-[a-f0-9]{8}$/.test(info.Name) &&
    !info.Mounts?.length && !info.HostConfig.Privileged && !info.HostConfig.AutoRemove && !info.State.Paused &&
    ["default","bridge"].includes(info.HostConfig.NetworkMode);
}

/** Only touch IDs captured for this operation. Never delete a user's old container.
 * If the switch fails, keep the failed candidate stopped and try to restore the name and state. */
export async function replaceSimple(target:string,id:string,expected:string,tag:string,imageId:string,call = api.docker,active = () => true) {
  const get = (id:string) => call<Inspection>(target,"GET","/containers/"+id+"/json");
  const before = await get(id);
  const image = await call<{Id:string;Config?:{Volumes?:object}}>(target,"GET","/images/"+encodeURIComponent(tag)+"/json");
  if (!active() || before.Id!==id || before.Image!==expected || before.Config.Image!==tag || image.Id!==imageId || !simpleContainer(before) || Object.keys(image.Config?.Volumes ?? {}).length) throw Error("Container or image changed, or mounts required");
  const name=before.Name.replace(/^\//, "");
  const suffix=crypto.randomUUID().slice(0,8);
  const { PortBindings } = before.HostConfig;
  const candidateName = name+"-candidate-"+suffix;
  const link = backupLink(before,suffix);
  // Prepare and inspect before stopping the old instance. Tags can move during a pull.
  const candidate=await call<{Id:string}>(target,"POST","/containers/create?name="+encodeURIComponent(candidateName),{
    Image:tag, ExposedPorts:before.Config.ExposedPorts, Labels:{"io.qshell.template":"simple-v1", [previousLabel]:link},HostConfig:{PortBindings,RestartPolicy:{Name:"no"}},
  });
  const created=await get(candidate.Id);
  if (candidate.Id===id || created.Id!==candidate.Id || created.Name!=="/"+candidateName || created.Image!==imageId
    || created.State.Running || !simpleContainer(created) || created.Config.Labels[previousLabel]!==link
    || created.HostConfig.RestartPolicy.Name!=="no") throw Error("Candidate verification failed. Check the retained instances");
  const current = await get(id);
  if (!active() || current.Name !== before.Name || current.Id !== id || current.Image !== before.Image
    || current.State.Running !== before.State.Running || !simpleContainer(current)
    || JSON.stringify(current.HostConfig) !== JSON.stringify(before.HostConfig)) throw Error("Container changed. Candidate left stopped");
  return switchReplacement(call, target, before, candidate.Id, suffix, before.HostConfig.RestartPolicy);
}

export interface RestartPolicy { Name:string; MaximumRetryCount?:number }

/** The candidate has already been verified and has no restart policy. Leave
 * both instances recoverable if a network failure interrupts the switch. */
export async function switchReplacement(call: typeof api.docker, target:string, before:Inspection, candidateId:string, suffix:string, policy:RestartPolicy, originalCandidateName?:string) {
  const id = before.Id;
  const name = before.Name.replace(/^\//, "");
  const backup = name + "-backup-" + suffix;
  const post = (id:string,path:string) => call(target,"POST","/containers/"+id+"/"+path);
  const rename = (id:string,next:string) => post(id,"rename?name="+encodeURIComponent(next));
  const update = (id:string, RestartPolicy:RestartPolicy) => call(target,"POST","/containers/"+id+"/update",{RestartPolicy});
  let moved=false, switched=false, policyAttempted=false;
  try {
    if (before.State.Running) await post(id,"stop");
    await rename(id,backup);
    moved=true;
    await rename(candidateId,name);
    switched=true;
    await post(candidateId,"start");
    for (let i=0;i<30;i++) {
      await new Promise(resolve=>setTimeout(resolve,1000));
      const { State }=await call<Inspection>(target,"GET","/containers/"+candidateId+"/json");
      if (!State.Running || State.Health?.Status==="unhealthy") throw Error("Container failed startup");
      if (!State.Health || State.Health.Status === "healthy") {
        if (policy.Name && policy.Name !== "no") {
          policyAttempted=true;
          await update(candidateId,policy);
        }
        if (before.HostConfig.RestartPolicy.Name && before.HostConfig.RestartPolicy.Name !== "no") {
          await update(id,{ Name:"no" });
        }
        return backup;
      }
    }
    throw Error("Health check timed out");
  } catch (error) {
    if (switched) {
      if (policyAttempted) await update(candidateId,{Name:"no"}).catch(() => {});
      // The failed candidate may already have exited (HTTP 304 on stop).
      await post(candidateId,"stop");
      await rename(candidateId,originalCandidateName ?? name+"-failed-"+suffix);
    }
    if (moved) await rename(id,name);
    if (before.State.Running) await post(id,"start");
    throw error;
  }
}
