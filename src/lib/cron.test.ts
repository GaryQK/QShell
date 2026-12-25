import { describe, expect, it } from "vitest";
import { editCrontab, parseCrontab } from "./cron";

const TABLE = `# Nightly backup, runs at 3
MAILTO=ops@example.com
0 3 * * * /opt/backup.sh --all
# */5 * * * mon-fri curl http://x
@reboot /opt/start.sh
`;

describe("crontab", () => {
  it("finds enabled and disabled jobs but not comments", () => {
    expect(parseCrontab(TABLE)).toEqual([
      { line: 2, enabled: true, schedule: "0 3 * * *", command: "/opt/backup.sh --all" },
      { line: 3, enabled: false, schedule: "*/5 * * * mon-fri", command: "curl http://x" },
      { line: 4, enabled: true, schedule: "@reboot", command: "/opt/start.sh" },
    ]);
  });

  it("edits one line and keeps the rest", () => {
    const job = parseCrontab(TABLE)[0]!;
    expect(editCrontab(TABLE, 2, { ...job, enabled: false })).toBe(TABLE.replace("0 3 *", "# 0 3 *"));
    expect(editCrontab(TABLE, 4, null)).toBe(TABLE.replace("@reboot /opt/start.sh\n", ""));
    expect(editCrontab("", null, { enabled: true, schedule: "@daily", command: "x" })).toBe("@daily x\n");
    expect(editCrontab("@daily x\n", 0, null)).toBe("");
  });
});
