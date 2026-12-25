import type { Container } from "./docker";

/** Use Docker's list summary, not per-container inspections that expose Env,
 * health command output and credentials. Running without a probe is not healthy. */
export function condition(c:Container) {
  if (c.State === "dead" || c.State === "restarting") return c.State;
  if (c.State === "exited" && /^Exited \([1-9]\d*\)/i.test(c.Status)) return "failed";
  if (c.State !== "running") return "inactive";
  if (/\(unhealthy\)/i.test(c.Status)) return "unhealthy";
  if (/\(healthy\)/i.test(c.Status)) return "healthy";
  if (/\(health: starting\)/i.test(c.Status)) return "starting";
  return "unverified";
}
export type Condition = ReturnType<typeof condition>;
export const problem = (state:Condition) => ["dead","restarting","failed","unhealthy"].includes(state);

/** Missing containers are forgotten, never reported as recovered. A restart
 * may pass through starting; wait for a successful probe or running state. */
export function healthChanges(rows:Container[], last?:Map<string,Condition>) {
  const states = new Map<string,Condition>();
  let raised = 0, recovered = 0;
  for (const row of rows) {
    const status = condition(row), before = last?.get(row.Id);
    const alarm = before && problem(before);
    if (last && problem(status) && !alarm) raised++;
    if (alarm && (status === "healthy" || (status === "unverified" && before !== "unhealthy"))) recovered++;
    if (alarm && (status === "starting" || (status === "unverified" && before === "unhealthy"))) {
      states.set(row.Id, before);
    } else states.set(row.Id, status);
  }
  return {states, raised, recovered};
}
