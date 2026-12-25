import { containerName, type Container, type Image } from "./docker";
import { imageTag, repositoryDigests, compareRegistry } from "./imageUpdates";

export const batchLimit = 50;
export type Original = { tag: string | null; imageId: string | null };
export type CheckResult = "digestMatches" | "digestDiffers" | "digestUnknown";
export interface TagGroup {
  reference: string;
  containers: { name: string; drift: boolean; hashes: string[] }[];
}

/** Container summaries can show an ID instead of the configured tag after a pull. */
export function needsOriginal(c: Container) {
  return !c.ImageID || /^(?:sha256:)?[a-f0-9]{12,64}$/i.test(c.Image);
}

/** Group requests, not results: replicas sharing a tag can run different image IDs. */
export function tagGroups(containers: Container[], images: Image[], originals: Map<string, Original>) {
  const groups = new Map<string, TagGroup>();
  const skipped: string[] = [];
  const byId = new Map(images.map(i => [i.Id, i]));
  const tags = new Map<string, string>();
  for (const image of images) for (const name of image.RepoTags ?? []) {
    const tag = imageTag(name);
    if (tag) tags.set(tag.reference, image.Id);
  }
  for (const c of containers) {
    const source = needsOriginal(c) ? originals.get(c.Id) : { tag: c.Image, imageId: c.ImageID };
    const tag = imageTag(source?.tag ?? "");
    if (!tag || !source?.imageId || (c.ImageID && c.ImageID !== source.imageId)) {
      skipped.push(containerName(c));
      continue;
    }
    const { reference, repository } = tag;
    const group = groups.get(reference) ?? { reference, containers: [] };
    const local = tags.get(reference);
    group.containers.push({
      name: containerName(c), drift: !!local && local !== source.imageId,
      hashes: repositoryDigests(byId.get(source.imageId), repository),
    });
    groups.set(reference, group);
  }
  return { groups: [...groups.values()].sort((a,b) => a.reference.localeCompare(b.reference)), skipped };
}

export function digestResults(group: TagGroup, remote: string | null): CheckResult[] {
  return group.containers.map(c => compareRegistry(c.hashes, remote));
}

/** Only the current run can dequeue work. Cancellation also aborts the in-flight IPCs. */
export async function runQueue<T>(items: T[], current: () => boolean, task: (item: T) => Promise<void>) {
  let cursor = 0;
  async function worker() {
    while (current() && cursor < items.length) await task(items[cursor++]);
  }
  await Promise.all([worker(), worker()]);
}
