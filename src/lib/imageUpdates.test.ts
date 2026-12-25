import { afterEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { compareRegistry, imageTag, localTag, pullImage } from "./imageUpdates";

afterEach(() => vi.restoreAllMocks());
const one = "sha256:" + "1".repeat(64), two = "sha256:" + "2".repeat(64);

it("resolves aliases and default tags without treating registry ports as tags", () => {
  expect(imageTag("nginx")).toEqual(imageTag("index.docker.io/library/nginx:latest"));
  expect(imageTag("user/demo:V1")?.reference).toBe("docker.io/user/demo:V1");
  expect(imageTag("nas:5000/team/web")?.reference).toBe("nas:5000/team/web:latest");
  expect(imageTag("localhost/web:dev")?.repository).toBe("localhost/web");
});

it("does not turn digests, credentials, URLs or path metacharacters into requests", () => {
  for (const ref of [one, "web@"+one, "a".repeat(64), "host:65536/app", "host:0/app", "foo/bar:?", "foo/../x", "foo:bar@host/image", "https://host/x", "foo//x", "foo%2Fx", "foo#frag", "foo\nx", "-web", "demo:", "Upper/demo"]) {
    expect(imageTag(ref), ref).toBeUndefined();
  }
});

it("matches only repository digests for the exact local tag, never the image ID", () => {
  const image = { Id: two, RepoTags: ["web:latest"], RepoDigests: ["other@"+two, "docker.io/library/web@"+one, "web@"+one], Size: 0, Created: 0 };
  const local = localTag([image], imageTag("web")!);
  expect(local).toEqual({ id: two, digests: [one] });
  expect(localTag([image], imageTag("web:dev")!)).toBeUndefined();
  expect(compareRegistry(local!.digests, two)).toBe("digestDiffers");
  expect(compareRegistry(local!.digests, one)).toBe("digestMatches");
  expect(compareRegistry([], one)).toBe("digestUnknown");
  expect(compareRegistry([one], "sha256:0")).toBe("digestUnknown");
});

it("accepts split pull records but rejects incomplete responses and embedded errors", async () => {
  const stream = vi.spyOn(api, "dockerStream");
  const run = (end: string) => {
    stream.mockImplementationOnce(async (_id, _target, _verb, _path, _demux, send) => {
      for (const chunk of ['{"sta','tus":"ok"}\n', end]) send(new TextEncoder().encode(chunk));
    });
    return pullImage("a", "web:latest");
  };
  await run("");
  await expect(run('{"errorDetail":{"message":"denied"}}\n')).rejects.toThrow("denied");
  await expect(run('{"err')).rejects.toThrow("Incomplete");
});
