import { onBeforeUnmount } from "vue";
import { api, savedTarget, type DockerReportQuery } from "@/lib/api";
import { useDataStore } from "@/stores/data";

/** Each dialog owns its SSH reads. Never retry against a changed target. */
export function useDockerReports(target: string) {
  const host = useDataStore().hosts.find(h => h.id === target);
  const expected = host && savedTarget(host);
  const requests = new Set<string>();
  let generation = 0;
  function cancel() {
    generation++;
    for (const id of requests) void api.stopMonitor(id).catch(() => {});
    requests.clear();
  }
  onBeforeUnmount(cancel);
  async function read<Q extends DockerReportQuery>(query: Q) {
    const id = "docker-report:" + crypto.randomUUID();
    requests.add(id);
    try { return await api.dockerReport(id, target, query, expected); }
    finally { requests.delete(id); }
  }
  return { read, cancel, expected, get generation() { return generation; } };
}
