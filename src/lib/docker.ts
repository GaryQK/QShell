import { condition, problem } from "./containerHealth";

/** The parts of the Docker Engine API that QShell reads. */
export interface Container {
  Id: string;
  Names: string[];
  Image: string;
  ImageID?: string;
  State: string;
  Status: string;
  Labels: Record<string, string>;
  Ports: { IP?: string; PrivatePort: number; PublicPort?: number; Type: string }[];
}

export interface Image {
  Id: string;
  RepoTags: string[] | null;
  RepoDigests?: string[] | null;
  Created: number;
  Size: number;
}

export interface Volume {
  Name: string;
  Driver: string;
  Mountpoint: string;
}

export interface Net {
  Id: string;
  Name: string;
  Driver: string;
  IPAM?: { Config?: { Subnet: string }[] | null };
}

interface CpuStats {
  cpu_usage?: { total_usage?: number; percpu_usage?: number[] };
  system_cpu_usage?: number;
  online_cpus?: number;
}

export interface Stats {
  read?: string;
  cpu_stats?: CpuStats;
  precpu_stats?: CpuStats;
  networks?: Record<string, { rx_bytes?: number; tx_bytes?: number }>;
  blkio_stats?: { io_service_bytes_recursive?: { major: number; minor: number; op: string; value: number }[] | null };
  memory_stats?: { usage?: number; limit?: number; stats?: { inactive_file?: number; total_inactive_file?: number } };
}

export type ComposeAction = "pull" | "restart" | "up" | "down" | "update" | "recreate";
export const projectStates = ["running", "partial", "stopped", "attention"] as const;
export type ProjectState = typeof projectStates[number];
export interface Project {
  conflict: boolean;
  name: string;
  directory: string;
  files: string[];
  containers: Container[];
}

export const containerName = (c: Container) => (c.Names[0] ?? c.Id.slice(0, 12)).replace(/^\//, "");

/** 100% means one full core, as in `docker stats`. */
export function cpuPercent({ cpu_stats: now, precpu_stats: before }: Stats): number | null {
  const used = (now?.cpu_usage?.total_usage ?? NaN) - (before?.cpu_usage?.total_usage ?? NaN);
  const system = (now?.system_cpu_usage ?? NaN) - (before?.system_cpu_usage ?? NaN);
  const cores = now?.online_cpus || now?.cpu_usage?.percpu_usage?.length || 1;
  const percent = (used / system) * cores * 100;
  return used >= 0 && system > 0 && Number.isFinite(percent) ? percent : null;
}

/** Leaves out the page cache, as `docker stats` does. */
export function memoryUsed({ memory_stats: m }: Stats): number | null {
  if (m?.usage == null || !Number.isFinite(m.usage) || m.usage < 0) return null;
  const cache = m.stats?.inactive_file ?? m.stats?.total_inactive_file ?? 0;
  return cache >= 0 && cache < m.usage ? m.usage - cache : m.usage;
}

export function portList(c: Container): string[] {
  const ports = c.Ports.filter((p) => p.PublicPort).map((p) => `${p.PublicPort}:${p.PrivatePort}${p.Type === "tcp" ? "" : `/${p.Type}`}`);
  // IPv4 and IPv6 bindings are listed separately.
  return [...new Set(ports)];
}

export function composeProjects(containers: Container[]): Project[] {
  const projects = new Map<string, Project>();
  for (const c of containers) {
    const name = c.Labels?.["com.docker.compose.project"];
    if (!name) continue;
    const directory = c.Labels["com.docker.compose.project.working_dir"] ?? "";
    const files = (c.Labels["com.docker.compose.project.config_files"] ?? "").split(",");
    const project = projects.get(name) ?? { name, directory, files, containers: [], conflict: false };
    // A project name alone is not sufficient to choose which configuration to execute.
    if (!directory || files.includes("") || project.directory !== directory || project.files.join(",") !== files.join(",")) {
      project.conflict = true;
    }
    project.containers.push(c);
    projects.set(name, project);
  }
  return [...projects.values()].sort((a, b) => a.name.localeCompare(b.name));
}

export function projectSummary(project: Project) {
  const { containers } = project;
  const running = containers.filter(c => c.State === "running").length;
  const problems = containers.filter(c => problem(condition(c))).length;
  const state: ProjectState = problems ? "attention" : running === containers.length ? "running"
    : !running && containers.every(c => ["exited", "created"].includes(c.State)) ? "stopped" : "partial";
  const services = new Set(containers.map(c => c.Labels["com.docker.compose.service"] || c.Id)).size;
  const search = [project.name, project.directory, ...containers.flatMap(c => [containerName(c), c.Image, c.Labels["com.docker.compose.service"]])].join(" ");
  return { ...project, running, services, problems, state, search };
}
