import { expect, it } from "vitest";
import { digestResults, needsOriginal, runQueue, tagGroups } from "./dockerBatch";
import type { Container, Image } from "./docker";

const hash = "sha256:" + "b".repeat(64);
const other = "sha256:" + "d".repeat(64);
const container = (id: string, image: string, imageId: string): Container => ({
  Id: id, Image: image, ImageID: imageId, Names: ["/" + id], Labels: {}, Ports: [], State: "running", Status: "Up",
});
const images: Image[] = [
  { Id: "new", RepoTags: ["nginx:latest"], RepoDigests: ["nginx@"+hash], Created: 1, Size: 20 },
  { Id: "old", RepoTags: null, RepoDigests: ["another@"+hash,"nginx@"+other], Created: 0, Size: 20 },
];

it("requests an alias once while comparing replicas against their actual image IDs", () => {
  const { groups } = tagGroups([container("a", "docker.io/library/nginx", "new"), container("b", "nginx:latest", "old"), container("c", "nginx", "missing")], images, new Map());
  expect(groups).toHaveLength(1);
  expect(groups[0].reference).toBe("docker.io/library/nginx:latest");
  expect(groups[0].containers.map(c => c.drift)).toEqual([false, true, true]);
  expect(digestResults(groups[0], hash)).toEqual(["digestMatches", "digestDiffers", "digestUnknown"]);
});

it("recovers a moved tag only on the original image and skips pinned and unreadable references", () => {
  const source = container("a", hash, hash);
  expect(needsOriginal(source)).toBe(true);
  const { groups, skipped } = tagGroups([source, container("b", "nginx@"+hash, "old"), container("c", hash, hash), container("d", hash, hash)], images,
    new Map([["a", {tag:"nginx", imageId:hash}], ["c",{tag:"other", imageId:"changed"}]]));
  expect(groups.map(g => g.reference)).toEqual(["docker.io/library/nginx:latest"]);
  expect(skipped).toEqual(["b", "c", "d"]);
});

it("limits parallel reads and stops dequeuing on cancellation", async () => {
  let current = true, active = 0, peak = 0;
  const started: number[] = [];
  await runQueue([1,2,3,4,5], () => current, async n => {
    started.push(n);
    peak = Math.max(peak, ++active);
    await Promise.resolve();
    active--;
    current = false;
  });
  expect(peak).toBe(2);
  expect(started).toEqual([1,2]);
});
