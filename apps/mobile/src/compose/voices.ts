import { managesPage } from "../members/api";
import { isPublic } from "../organisations/api";
import type { AccountApi, Outcome } from "../session/controller";
import { type Problem, pageRefusal } from "../session/problems";

/** The organisation that a new post is by, as the composer needs it. */
export type Speaker = {
  readonly id: string;
  readonly name: string;
  /** The language of its newest post, or null while nothing states one. */
  readonly language: string | null;
  /** Whether the account is its owner or admin, who act for it in each of its projects. */
  readonly manages: boolean;
};

/** The language a post or a story by `voice` carries until the person chooses one, and those to choose from. */
export function languagesOf(voice: Speaker | null, device: readonly string[], isShared = false) {
  // By an organisation it is that of its posts: the device's could tell who of
  // its members wrote it.
  const usual = voice === null ? (isShared ? null : (device[0] ?? null)) : voice.language;
  return { usual, offered: usual === null || device.includes(usual) ? device : [usual, ...device] };
}

const cannot = (why: Extract<Problem, { kind: "voice" }>["why"]) =>
  ({ ok: false, problem: { kind: "voice", why } }) as const;

/** Reads whether the account may post as the organisation, and whether this device can. */
export async function readSpeaker(api: AccountApi, id: string): Promise<Outcome<Speaker>> {
  const page = await api.organisations.read(id);
  if (!page.ok) return pageRefusal(page.problem) === "not_found" ? cannot("role") : page;
  const { name, role } = page.value;
  if (role === "member") return cannot("role");
  if (!isPublic(page.value)) return cannot("not_public");
  const [voice, posts] = await Promise.all([api.voice.read(id), api.readPostsOf(id, null)]);
  if (!voice.ok) return voice;
  if (!voice.value.held.includes("voice")) return cannot("key");
  const newest = posts.ok ? posts.value.posts.find((post) => post.kind === "text") : undefined;
  const language = newest?.kind === "text" ? newest.language : null;
  return { ok: true, value: { id, name, language, manages: managesPage({ role }) } };
}
