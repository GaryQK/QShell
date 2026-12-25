import { api } from "./api";
import type { Image } from "./docker";

const digest = /^sha256:[0-9a-f]{64}$/;

/** Normalize only familiar mutable references. Never interpret image IDs,
 * digests, URL syntax or ambiguous registry names as a Hub repository. */
export function imageTag(input: string) {
  if (!input || input.length > 384 || /[^a-zA-Z0-9._:/-]/.test(input) || /^sha256:|^[a-f0-9]{12,64}$/i.test(input)) return;
  const colon = input.lastIndexOf(":");
  const tagged = colon > input.lastIndexOf("/");
  const tag = tagged ? input.slice(colon + 1) : "latest";
  if (!/^[\w][\w.-]{0,127}$/.test(tag)) return;
  const parts = (tagged ? input.slice(0, colon) : input).split("/");
  let host = "docker.io";
  if (parts.length > 1 && (/[.:]/.test(parts[0]) || parts[0] === "localhost")) {
    host = parts.shift()!;
    const [domain, port, ...extra] = host.split(":");
    if (extra.length || domain.split(".").some(p => !/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(p))) return;
    if (port !== undefined && (!/^[1-9]\d{0,4}$/.test(port) || +port > 65535)) return;
    if (host === "index.docker.io") host = "docker.io";
  }
  if (parts.some(p => !/^[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*$/.test(p))) return;
  if (host === "docker.io" && parts.length === 1) parts.unshift("library");
  const repository = [host, ...parts].join("/");
  if (repository.length > 255) return;
  return { repository, reference: repository + ":" + tag };
}

export function localTag(images: Image[], ref: NonNullable<ReturnType<typeof imageTag>>) {
  const image = images.find(i => i.RepoTags?.some(t => imageTag(t)?.reference === ref.reference));
  if (!image) return;
  return { id: image.Id, digests: repositoryDigests(image, ref.repository) };
}

/** A single local image may have been tagged and pushed to unrelated repositories. */
export function repositoryDigests(image: Image | undefined, repository: string) {
  const digests = new Set<string>();
  for (const item of image?.RepoDigests ?? []) {
    const [name, hash, ...extra] = item.split("@");
    if (!extra.length && digest.test(hash) && imageTag(name)?.repository === repository) digests.add(hash);
  }
  return [...digests].sort();
}

/** Manifest/index digests are not image IDs. A mismatch alone is not proof
 * that the engine will select different layers on this host's platform. */
export function compareRegistry(local: string[], remote: unknown) {
  if (!local.length || typeof remote !== "string" || !digest.test(remote)) return "digestUnknown";
  return local.includes(remote) ? "digestMatches" : "digestDiffers";
}

/** A 200 pull stream can still contain a JSON error or end mid-record. */
export async function pullImage(target: string, reference: string, progress?: (line: string) => void) {
  const decoder = new TextDecoder();
  let rest = "", failure = "", received = false;
  await api.dockerStream(crypto.randomUUID(), target, "POST", "/images/create?fromImage=" + encodeURIComponent(reference), false, chunk => {
    if (failure) return;
    const lines = (rest + decoder.decode(chunk, { stream: true })).split("\n");
    rest = lines.pop()!;
    if (rest.length > 128 * 1024) failure = "Invalid pull response";
    for (const line of lines) {
      if (!line.trim()) continue;
      try {
        const event = JSON.parse(line);
        if (event.error || event.errorDetail) { failure = event.error || event.errorDetail.message || "Pull failed"; return; }
        if (event.status) received = true;
        progress?.([event.id, event.status, event.progress].filter(Boolean).join(" "));
      } catch { failure = "Invalid pull response"; return; }
    }
  });
  if (failure || !received || (rest + decoder.decode()).trim()) throw Error(failure || "Incomplete pull response");
}
