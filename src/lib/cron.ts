export interface CronJob {
  /** Line number in the crontab. */
  line: number;
  enabled: boolean;
  schedule: string;
  command: string;
}

const FIELD = String.raw`[\d*][\d*,/\-]*|(?:[a-zA-Z]{3})(?:[-,][a-zA-Z]{3})*`;
const JOB = new RegExp(
  String.raw`^\s*(#\s*)?(@(?:reboot|yearly|annually|monthly|weekly|daily|midnight|hourly)|(?:(?:${FIELD})\s+){4}(?:${FIELD}))\s+(\S.*)$`,
);

/** Finds the jobs in a crontab, including ones that are commented out. */
export function parseCrontab(text: string): CronJob[] {
  return text.split("\n").flatMap((raw, line) => {
    const match = JOB.exec(raw);
    if (!match) return [];
    return [{ line, enabled: !match[1], schedule: match[2]!.replace(/\s+/g, " "), command: match[3]!.trimEnd() }];
  });
}

/** Changes one line and leaves comments and variables as they are. */
export function editCrontab(text: string, line: number | null, job: Omit<CronJob, "line"> | null): string {
  const lines = text.replace(/\n$/, "").split("\n");
  if (lines.length === 1 && lines[0] === "") lines.pop();
  const value = job && `${job.enabled ? "" : "# "}${job.schedule} ${job.command}`;
  if (line === null) lines.push(...(value ? [value] : []));
  else lines.splice(line, 1, ...(value ? [value] : []));
  return lines.length ? `${lines.join("\n")}\n` : "";
}
