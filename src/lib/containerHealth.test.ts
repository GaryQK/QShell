import { expect, it } from "vitest";
import type { Container } from "./docker";
import { condition, healthChanges } from "./containerHealth";

const row = (Status:string,State="running",Id="web"):Container => ({ Id,State,Status,Names:["/"+Id],Image:"web",Labels:{},Ports:[] });
const good = row("Up 6 minutes (healthy)"), bad = row("Up 8 minutes (unhealthy)"), starting = row("Up (health: starting)");
it("distinguishes missing probes, starting, explicit health and nonzero exits", () => {
  expect([good,bad,starting,row("Up"),row("Paused","paused"),row("Exited (137) 1 minute ago","exited"),row("Exited (0)","exited")].map(condition))
    .toEqual(["healthy","unhealthy","starting","unverified","inactive","failed","inactive"]);
});
it("starts silently and groups continuous faults without inventing recoveries", () => {
  const first = healthChanges([bad]);
  expect(first.raised).toBe(0);
  const transition = healthChanges([starting],first.states);
  expect(transition.recovered).toBe(0);
  const unchanged = healthChanges([bad],transition.states);
  expect(unchanged.raised).toBe(0);
  expect(healthChanges([],unchanged.states).recovered).toBe(0);
  expect(healthChanges([row("Up")],first.states).recovered).toBe(0);
  const fixed = healthChanges([good],unchanged.states);
  expect(fixed.recovered).toBe(1);
  expect(healthChanges([bad,row("Dead","dead","cache")],fixed.states).raised).toBe(2);
});
