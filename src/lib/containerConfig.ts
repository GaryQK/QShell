import type { api } from "./api";
import { backupLink, previousLabel, creationPlan, switchReplacement, type Inspection, type RestartPolicy } from "./containerPlan";

export type ConfigInfo = Inspection & {
  State: { StartedAt?: string; Restarting?: boolean; Dead?: boolean; Status?: string };
  Config: { Env?: string[]; Volumes?: object; Hostname?: string; Domainname?: string };
  NetworkSettings?: { Networks?: Record<string,unknown> };
  HostConfig: { RestartPolicy: RestartPolicy; [key: string]: unknown };
};
export interface ConfigForm {
  restart: string;
  retries: number;
  network: string;
  ports: string;
  mounts: string;
  env: string;
}
export const policies = ["no", "unless-stopped", "always", "on-failure"];
export const managed = (labels?: Record<string,string>) => !!(labels?.["com.docker.compose.project"] || labels?.["com.docker.swarm.service.id"]);
const supported = (info: ConfigInfo) => !managed(info.Config.Labels) && !info.HostConfig.AutoRemove && !info.State.Dead && !info.State.Restarting && !info.State.Paused;
const lines = (text:string) => text.split(/\r?\n/).filter(line => line.trim());
const keyOf = (pair:string) => pair.split("=", 1)[0];
const nameOf = (info:ConfigInfo) => info.Name.replace(/^\//, "");
const invalid = (key:string): never => { throw Error(key); };

function readOnlyMounts(text:string) {
  const used = new Set<string>();
  const absolute = (path:string) => path.startsWith("/") && !/[\x00-\x1f\x7f]/.test(path) && path.slice(1).split("/").every(p => p && p !== "." && p !== "..");
  return lines(text).map(line => {
    const [Source,Target,...extra] = line.trim().split(":");
    if (extra.length || !Source || !Target || !absolute(Source) || !absolute(Target) || used.has(Target)
      || !/^\/(volume\d+|share|srv|mnt|data|home)\//.test(Source) || /\.sock$/i.test(Source)) invalid("configMountError");
    used.add(Target);
    return { Type: "bind", Source, Target, ReadOnly: true };
  });
}

/** Never infer existing bindings from the container list: it omits host IPs,
 * stopped bindings and mount options. Do not silently convert a complex container. */
export function advancedFields(info: ConfigInfo, candidate = false) {
  const h = info.HostConfig;
  const networks = Object.keys(info.NetworkSettings?.Networks ?? {});
  const network = h.NetworkMode === "none" ? "none" : "bridge";
  const vars = info.Config.Env ?? [];
  if ((!candidate && !info.State.Running) || !supported(info) || h.Privileged || !["default", "bridge", "none"].includes(h.NetworkMode)
    || !["simple-v1", "custom", "configured-v1"].includes(info.Config.Labels?.["io.qshell.template"])
    || Object.keys(info.Config.Volumes ?? {}).length || networks.some(n => n !== network)
    || (!candidate && info.NetworkSettings?.Networks && !networks.length)
    || vars.some(v => !/^[A-Za-z_][A-Za-z0-9_]*=/.test(v)) || new Set(vars.map(keyOf)).size !== vars.length
    || [h.Binds,h.VolumesFrom,h.Devices,h.DeviceRequests,h.Links,h.CapAdd,h.CapDrop,h.SecurityOpt,h.Tmpfs,h.ExtraHosts,h.Dns,h.DnsOptions,h.DnsSearch,
        h.Sysctls,h.DeviceCgroupRules,h.Ulimits,h.GroupAdd,h.StorageOpt,h.BlkioWeightDevice,h.BlkioDeviceReadBps,
        h.BlkioDeviceWriteBps,h.BlkioDeviceReadIOps,h.BlkioDeviceWriteIOps].some(v => v && Object.keys(v).length)
    || h.PublishAllPorts || h.ReadonlyRootfs || h.Memory || h.NanoCpus || h.CpuQuota || h.CpuShares || h.PidMode
    || h.MemoryReservation || h.MemorySwap || h.CpusetCpus || h.CpusetMems || h.CpuPeriod || h.BlkioWeight
    || h.UTSMode || h.UsernsMode || h.CgroupParent || h.VolumeDriver || h.OomKillDisable || h.PidsLimit
    || (h.Runtime && h.Runtime !== "runc") || (h.IpcMode && h.IpcMode !== "private" && h.IpcMode !== "shareable")) return;
  const mappings: string[] = [];
  for (const [port, bindings] of Object.entries(h.PortBindings ?? {})) {
    if (!/^\d+\/tcp$/.test(port) || !Array.isArray(bindings) || !bindings.length) return;
    for (const binding of bindings) {
      if (binding.HostIp !== "127.0.0.1" || !/^\d+$/.test(binding.HostPort)) return;
      mappings.push(binding.HostPort + ":" + port.split("/")[0]);
    }
  }
  const mounts = (info.Mounts ?? []) as {Type:string; Source:string; Destination:string; RW:boolean}[];
  if (mounts.some(m => m.Type !== "bind" || m.RW !== false) || (mounts.length && info.Config.Labels["io.qshell.template"] !== "configured-v1")) return;
  // Only reproduce plain read-only bind specs. Never drop propagation or other options.
  const requests = (h.Mounts ?? []) as { Type:string; Target:string; Source:string; ReadOnly:boolean }[];
  if (!Array.isArray(requests) || requests.length !== mounts.length || requests.some(r =>
    r.Type !== "bind" || !r.ReadOnly || !mounts.some(m => m.Source === r.Source && m.Destination === r.Target)
    || Object.keys(r).some(k => !["Type","Target","Source","ReadOnly"].includes(k)))) return;
  const spec = mounts.map(m => m.Source + ":" + m.Destination).join("\n");
  try { readOnlyMounts(spec); } catch { return; }
  return { network, ports: mappings.join("\n"), mounts: spec };
}

export function configDraft(info:ConfigInfo) {
  if (!supported(info)) invalid("configUnsupported");
  const advanced = advancedFields(info);
  const restart = info.HostConfig.RestartPolicy;
  const form: ConfigForm = { restart: restart.Name || "no", retries: restart.MaximumRetryCount ?? 0,
    network: "", ports: "", mounts: "", env: "", ...advanced };
  return { form, advanced: !!advanced };
}

function environment(existing:string[], edits:string) {
  const seen = new Set<string>();
  const touched = new Set<string>();
  const replace = new Map<string,string>();
  for (const line of lines(edits)) {
    const remove = /^-[A-Za-z_][A-Za-z0-9_]*$/.test(line);
    if (!remove && (!/^[A-Za-z_][A-Za-z0-9_]*=/.test(line) || line.includes("\0"))) invalid("configEnvError");
    const key = remove ? line.slice(1) : keyOf(line);
    if (seen.has(key) || (remove && !existing.some(v => keyOf(v) === key))) invalid("configEnvError");
    seen.add(key);
    if (existing.includes(line)) continue;
    touched.add(key);
    if (!remove) replace.set(key, line);
  }
  return { values: [...existing.filter(v => !touched.has(keyOf(v))), ...replace.values()],
    keys: [...touched].map(k => (replace.has(k) ? "+ " : "− ") + k).join(", ") };
}

const describe = (policy: RestartPolicy) => policy.Name === "on-failure" ? policy.Name + ":" + (policy.MaximumRetryCount ?? 0) : policy.Name || "no";
export function configPlan(info:ConfigInfo, draft:ConfigForm) {
  const { form, advanced } = configDraft(info);
  const policy = { Name: draft.restart, MaximumRetryCount: draft.restart === "on-failure" ? draft.retries : 0 };
  if (!policies.includes(policy.Name) || !Number.isInteger(policy.MaximumRetryCount) || policy.MaximumRetryCount < 0 || policy.MaximumRetryCount > 100000) invalid("configPolicyError");
  const changes: { key:string; old:string; next:string }[] = [];
  function change(key:string, old:string, next:string) { if (old !== next) changes.push({key, old, next}); }
  change("configNetwork", form.network, draft.network);
  const normalize = (text:string, ports = false) => lines(text).map(s => {
    const pair = ports && /^(\d{1,5}):(\d{1,5})$/.exec(s.trim());
    return pair ? Number(pair[1])+":"+Number(pair[2]) : s.trim();
  }).sort().join("\n");
  draft = { ...draft, ports: normalize(draft.ports, true), mounts: normalize(draft.mounts) };
  change("configPorts", normalize(form.ports), draft.ports);
  change("configMounts", normalize(form.mounts), draft.mounts);
  const env = environment(info.Config.Env ?? [], draft.env);
  change("configEnv", "", env.keys);
  const recreate = changes.length !== 0;
  change("restartPolicy", describe(info.HostConfig.RestartPolicy), describe(policy));
  if (!changes.length) invalid("configNoChange");
  if (!recreate) return { changes, policy, body: null };
  if (!advanced || !["bridge","none"].includes(draft.network)) invalid("configUnsupported");
  if (draft.network === "none" && draft.ports.trim()) invalid("configOfflinePorts");
  const template = { name: nameOf(info), image: info.Config.Image, restart:"no", ports:draft.ports, env:"" };
  let plan;
  try { plan = creationPlan(template); } catch { return invalid("configPortError"); }
  const Mounts = readOnlyMounts(draft.mounts);
  const Config = { ...info.Config };
  if (Config.Hostname === info.Id.slice(0,12)) delete Config.Hostname;
  // Retain image defaults, but remove obsolete exposed ports that came from old bindings.
  const exposed = { ...Config.ExposedPorts } as Record<string,object>;
  for (const port of Object.keys(info.HostConfig.PortBindings ?? {})) delete exposed[port];
  const body = { ...Config, Env:env.values, ExposedPorts:{ ...exposed,...plan.ExposedPorts },
    Labels: { ...Config.Labels, "io.qshell.template":"configured-v1" },
    // Retain daemon settings (e.g. logging driver and security defaults).
    HostConfig: { ...info.HostConfig, ...plan.HostConfig, NetworkMode:draft.network, Mounts } };
  return { changes, policy, body };
}

// Re-read everything used to plan the switch. Do not compare ticking health
// counters or ephemeral addresses, which change without a configuration edit.
export function configSnapshot(c:ConfigInfo) {
  return JSON.stringify([c.Id,c.Name,c.Image,c.Config,c.HostConfig,c.Mounts,c.State.Status,c.State.StartedAt,
    c.State.Running,c.State.Paused,c.State.Restarting,Object.keys(c.NetworkSettings?.Networks ?? {}).sort()]);
}
export async function applyConfig(call:typeof api.docker, target:string, reviewed:ConfigInfo, form:ConfigForm, active:()=>boolean) {
  const get = (id:string) => call<ConfigInfo>(target,"GET","/containers/"+id+"/json");
  const recheck = async () => {
    const current = await get(reviewed.Id);
    if (!active() || !supported(current) || configSnapshot(current) !== configSnapshot(reviewed)) invalid("configStale");
  };
  const { body, policy } = configPlan(reviewed, form);
  await recheck();
  if (!body) {
    await call(target,"POST","/containers/"+reviewed.Id+"/update",{RestartPolicy:policy});
    return;
  }
  // Configuration editing must not also upgrade a moved image tag.
  const image = await call<{Id:string; Config?:{Volumes?:object; Env?:string[]}}>(target,"GET","/images/" + encodeURIComponent(body.Image) + "/json");
  if (!active() || image.Id !== reviewed.Image || Object.keys(image.Config?.Volumes ?? {}).length) invalid("configStale");
  const keys = new Set(body.Env.map(keyOf));
  if (image.Config?.Env?.some(v => !keys.has(keyOf(v)))) invalid("configImageEnv");
  const suffix = crypto.randomUUID().slice(0,8);
  const name = nameOf(reviewed) + "-candidate-" + suffix;
  const link = backupLink(reviewed,suffix);
  Object.assign(body.Labels, { [previousLabel]:link });
  const candidate = await call<{Id:string}>(target,"POST","/containers/create?name="+encodeURIComponent(name),body);
  if (!active()) invalid("configStale");
  const created = await get(candidate.Id);
  const actual = advancedFields(created, true);
  const ports = Object.entries(body.HostConfig.PortBindings).flatMap(([port, bindings]) =>
    bindings.map(b => b.HostPort + ":" + port.split("/")[0]));
  const mounts = body.HostConfig.Mounts.map(m => m.Source + ":" + m.Target);
  const same = (a:string[], b:string[]) => JSON.stringify([...a].sort()) === JSON.stringify([...b].sort());
  if (candidate.Id === reviewed.Id || created.Id !== candidate.Id || nameOf(created) !== name || created.Image !== reviewed.Image
    || created.Config.Labels?.[previousLabel] !== link || created.State.Running || created.HostConfig.RestartPolicy.Name !== "no" || created.Config.Image !== body.Image
    || !same(created.Config.Env ?? [], body.Env) || !actual || actual.network !== form.network
    || !same(lines(actual.mounts),mounts) || !same(lines(actual.ports),ports)) invalid("configCandidate");
  await recheck();
  return switchReplacement(call,target,reviewed,candidate.Id,suffix,policy);
}
