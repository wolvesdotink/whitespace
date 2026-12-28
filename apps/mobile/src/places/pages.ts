import { isPublic } from "../organisations/api";
import type { Project } from "../projects/api";
import type { AccountApi, AskedPlaces, Outcome, Post } from "../session/controller";
import { type PageKind, pageRefusal } from "../session/problems";

/** An organisation or project, as the choice of where a post shows needs it. */
export type PlacePage = {
  readonly id: string;
  /** Null once the account is no member and there is no public page to read. */
  readonly name: string | null;
  /**
   * Who sees a post there. One that only the members of a project see shows
   * nowhere else, whatever its author chose besides.
   */
  readonly readers: "everyone" | "members" | "nobody";
  /** When a project that only members see goes public, in seconds since the Unix epoch, if its owner announced it. */
  readonly publicAt: number | null;
  /** Whether the first paid part of its collaboration takes the project public at once. */
  readonly publicWithPart?: boolean;
  /** Whether the account can put a post there: once it left, or the project is archived, one that stands there only stays. */
  readonly takesPosts: boolean;
  /** Whether the account hides its membership, which a post there tells. */
  readonly hidesMembership?: boolean;
};

/** The pages a post shows on, at most one of each kind. */
export type ChosenPages = Readonly<Record<PageKind, PlacePage | null>>;

/** In the order in which a person chooses. */
export const PAGE_KINDS = ["organisation", "project"] as const satisfies readonly PageKind[];

export const NO_PAGES: ChosenPages = { organisation: null, project: null };

/**
 * Whether a post in `project` may show nowhere else while it is there. Of a
 * project the account left and cannot see, the app does not know it.
 */
export const hidesElsewhere = (project: PlacePage | null) =>
  project !== null && (project.readers === "members" || project.name === null);

/** Who sees a post at these places; "unknown" when that hangs on a project the app cannot see. */
export function readersOf(
  { organisation, project }: ChosenPages,
  onTimeline: boolean,
): "everyone" | "members" | "unknown" | "author" {
  if (hidesElsewhere(project)) return project?.name === null ? "unknown" : "members";
  const everyone =
    onTimeline || project?.readers === "everyone" || organisation?.readers === "everyone";
  return everyone ? "everyone" : "author";
}

/**
 * Who reads an own post: the hub's word, or, until it has said it of new
 * places, "author" of a post that is nowhere and null of every other.
 */
export function readByOf({ places, readers }: Extract<Post, { kind: "text" }>) {
  if (readers != null || places === undefined) return readers ?? null;
  const { organisation, project, onTimeline } = places;
  return organisation === null && project === null && !onTimeline ? "author" : null;
}

/** What the hub is asked to keep for `pages`. */
export const placesOf = (
  { organisation, project }: ChosenPages,
  onTimeline: boolean,
): AskedPlaces => ({
  organisation: organisation?.id ?? null,
  project: project?.id ?? null,
  onTimeline,
  ...(project?.readers === "members" && { membersOnly: true }),
});

/**
 * Where a new post for `pages` shows: also on its author's profile, unless a
 * project hides it there. Then it stays off the profile when the project
 * goes public, as nothing said it would show there.
 */
export const placesOfNew = (pages: ChosenPages) => placesOf(pages, !hidesElsewhere(pages.project));

/** Who sees a post or a story in `project`. */
export const readersOfProject = ({
  isPrivate,
  pageDown,
}: Pick<Project, "isPrivate" | "pageDown">): PlacePage["readers"] =>
  pageDown ? "nobody" : isPrivate ? "members" : "everyone";

/** Reads one page as its member, a project also as `organisation`, for which the account acts there, or as everyone does once the account left it. */
export async function readPlacePage(
  api: AccountApi,
  kind: PageKind,
  id: string,
  organisation: string | null = null,
): Promise<Outcome<PlacePage>> {
  const found = (
    name: string | null,
    readers: PlacePage["readers"],
    takesPosts: boolean,
    publicAt: number | null = null,
  ) => ({ ok: true, value: { id, name, readers, publicAt, takesPosts } }) as const;
  let problem: Parameters<typeof pageRefusal>[0];
  if (kind === "project") {
    const projects = organisation === null ? api.projects : api.projectsOf(organisation);
    const answer = await projects.read(id);
    if (answer.ok) {
      const { name, archived, publicAt, publicWithPart } = answer.value;
      const readers = readersOfProject(answer.value);
      if (readers === "nobody") return found(name, readers, !archived);
      const page = found(name, readers, !archived, readers === "members" ? publicAt : null);
      return { ok: true, value: { ...page.value, publicWithPart } };
    }
    problem = answer.problem;
  } else {
    const answer = await api.organisations.read(id);
    if (answer.ok) {
      const { name, hidden } = answer.value;
      const page = found(name, isPublic(answer.value) ? "everyone" : "nobody", true);
      return { ok: true, value: { ...page.value, hidesMembership: hidden } };
    }
    problem = answer.problem;
  }
  if (pageRefusal(problem) !== "not_found") return { ok: false, problem };
  const page = await api[`${kind}s`].readPublicPage(id);
  if (page.ok) return found(page.value.name, "everyone", false);
  return pageRefusal(page.problem) === "not_found" ? found(null, "nobody", false) : page;
}
