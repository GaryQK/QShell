import type { api } from "./api";
import { containerName, type Container } from "./docker";
import { advancedFields, configSnapshot, managed, type ConfigInfo } from "./containerConfig";
import { previousLabel, switchReplacement, type RestartPolicy } from "./containerPlan";

const backupName = /^([a-zA-Z0-9][a-zA-Z0-9_.-]*)-backup-([a-f0-9]{8})$/;
const fullId = /^[a-f0-9]{64}$/;
const template = (labels:Container["Labels"]) => !managed(labels) &&
  ["simple-v1", "custom", "configured-v1"].includes(labels?.["io.qshell.template"]);

// Treat the label as data, never as an API path, name or arbitrary update body.
function linkedPolicy(value:string | undefined, id:string, suffix:string): RestartPolicy | undefined {
  if (typeof value !== "string" || !fullId.test(id)) return;
  const match = /^([a-f0-9]{64}):([a-f0-9]{8}):(no|always|unless-stopped|on-failure):(0|[1-9]\d{0,5})$/.exec(value);
  if (!match || match[1] !== id || match[2] !== suffix) return;
  const count = Number(match[4]);
  if (count > 100000 || (match[3] !== "on-failure" && count !== 0)) return;
  return { Name:match[3], MaximumRetryCount:count };
}

export interface BackupRow {
  backup:Container;
  current?:Container;
  linked:boolean;
}

/** List legacy backups too, but never offer a write based on name alone. */
export function backupRows(containers:Container[]):BackupRow[] {
  const byName = new Map(containers.map(c => [containerName(c), c]));
  const rows:BackupRow[] = [];
  for (const backup of containers) {
    const match = backupName.exec(containerName(backup));
    if (!match || !template(backup.Labels)) continue;
    const current = byName.get(match[1]);
    const linked = !!current && fullId.test(current.Id) && current.Id !== backup.Id && template(current.Labels)
      && ["running", "exited"].includes(current.State) && backup.State === "exited"
      && !!linkedPolicy(current.Labels[previousLabel],backup.Id,match[2]);
    rows.push({backup, current, linked});
  }
  return rows.sort((a,b) => Number(b.linked)-Number(a.linked) || containerName(a.backup).localeCompare(containerName(b.backup)));
}

function matches(info:ConfigInfo, summary:Container) {
  return info.Id === summary.Id && info.Name === "/"+containerName(summary) && info.Image === summary.ImageID
    && info.State.Status === summary.State && info.State.Running === (summary.State === "running");
}

/** Check both inspections twice. Only a sanitized summary and a single-use
 * confirmation closure leave this function, not the old environment or command. */
export async function reviewBackup(call:typeof api.docker, target:string, row:BackupRow, active:()=>boolean) {
  const {current,backup} = row;
  if (!current || !backupRows([backup,current]).some(r => r.backup === backup && r.linked)) throw Error("backupUnavailable");
  const read = () => Promise.all([current,backup].map(c => call<ConfigInfo>(target,"GET","/containers/"+c.Id+"/json")));
  const [live,old] = await read();
  const oldName = containerName(backup);
  const policy = linkedPolicy(live.Config.Labels?.[previousLabel],old.Id,oldName.slice(-8));
  const oldFields = advancedFields(old,true);
  const liveFields = advancedFields(live,!live.State.Running);
  if (!active() || !matches(live,current) || !matches(old,backup) || !oldFields || !liveFields || !policy
    || live.Config.Labels[previousLabel] !== current.Labels[previousLabel] || old.HostConfig.RestartPolicy.Name !== "no") {
    throw Error("backupUnavailable");
  }
  const summary = (info:ConfigInfo) => ({name:info.Name.slice(1), id:info.Id, image:info.Config.Image, imageId:info.Image});
  let used = false;
  return {
    current:summary(live), backup:summary(old), policy, fields:oldFields,
    async restore() {
      if (used || !active()) throw Error("configStale");
      used = true;
      const [latest,retained] = await read();
      if (!active() || configSnapshot(latest) !== configSnapshot(live) || configSnapshot(retained) !== configSnapshot(old)) {
        throw Error("configStale");
      }
      // No pull, recreation or deletion. Preserve the original backup name on failure.
      return switchReplacement(call,target,live,old.Id,crypto.randomUUID().slice(0,8),policy,oldName);
    },
  };
}
