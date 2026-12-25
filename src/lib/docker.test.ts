import { describe, expect, it } from "vitest";
import { composeProjects, projectSummary, cpuPercent, memoryUsed, portList, type Container, type Stats } from "./docker";

const container = (over: Partial<Container>): Container => ({
  Id: "abc", Names: ["/web"], Image: "nginx", State: "running", Status: "Up", Labels: {}, Ports: [], ...over,
});

describe("docker", () => {
  it("computes usage the way docker stats does", () => {
    const stats: Stats = {
      cpu_stats: { cpu_usage: { total_usage: 300 }, system_cpu_usage: 2000, online_cpus: 4 },
      precpu_stats: { cpu_usage: { total_usage: 100 }, system_cpu_usage: 1000 },
      memory_stats: { usage: 1000, stats: { inactive_file: 400 } },
    };
    expect(cpuPercent(stats)).toBe(80);
    expect(memoryUsed(stats)).toBe(600);
  });

  it("merges IPv4 and IPv6 port bindings", () => {
    const Ports = [
      { IP: "0.0.0.0", PrivatePort: 80, PublicPort: 8080, Type: "tcp" },
      { IP: "::", PrivatePort: 80, PublicPort: 8080, Type: "tcp" },
      { PrivatePort: 443, Type: "tcp" },
    ];
    expect(portList(container({ Ports }))).toEqual(["8080:80"]);
  });

  it("reports states from detected replicas and keeps unhealthy running containers visible", () => {
    const Labels = { "com.docker.compose.project": "shop", "com.docker.compose.service": "frontend" };
    const summary = (...rows: Partial<Container>[]) => projectSummary(composeProjects(rows.map(row => container({ Labels, ...row })))[0]);
    expect(summary({}, {})).toMatchObject({ state: "running", services: 1, running: 2 });
    expect(summary({}, { State: "paused" }).state).toBe("partial");
    expect(summary({ State: "exited", Status: "Exited (0)" }).state).toBe("stopped");
    expect(summary({ State: "exited", Status: "Exited (1)" }).state).toBe("attention");
    expect(summary({ Status: "Up (unhealthy)" }, { State: "restarting" })).toMatchObject({ state: "attention", problems: 2, running: 1 });
    expect(summary({}).search).toContain("frontend");
  });

  it("blocks projects with missing or inconsistent label paths, including reordered overrides", () => {
    const row = (files: string) => container({ Labels: { "com.docker.compose.project":"app", "com.docker.compose.project.working_dir":"/a", "com.docker.compose.project.config_files":files } });
    const base = row("/a/a.yml,/a/b.yml");
    expect(composeProjects([base, base])[0].conflict).toBe(false);
    expect(composeProjects([row("")])[0].conflict).toBe(true);
    expect(composeProjects([base, row("/a/b.yml,/a/a.yml")])[0].conflict).toBe(true);
  });

  it("groups containers by compose project", () => {
    const Labels = { "com.docker.compose.project": "shop", "com.docker.compose.project.config_files": "/a/b.yml,/a/c.yml" };
    const [project] = composeProjects([container({ Labels }), container({}), container({ Labels })]);
    expect(project).toMatchObject({ name: "shop", files: ["/a/b.yml", "/a/c.yml"] });
    expect(project!.containers).toHaveLength(2);
  });
});
