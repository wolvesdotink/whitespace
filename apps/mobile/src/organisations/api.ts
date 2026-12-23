import type { ApiClient } from "@whitespace/api-client";
import {
  type Entry,
  isPageId,
  type OnAccountDeletion,
  type PagesApi,
  pageFrom,
  pagesApi,
  type SentEntry,
  type SentPage,
  type Words,
} from "../members/api";
import type { Outcome } from "../session/controller";
import { type Problem, problemOf, searchProblemOf } from "../session/problems";
import type { Page } from "../state/pagedList";

/** The roles, each with the rights of the ones before it. */
export const ROLES = ["member", "editor", "admin", "owner"] as const;
export type Role = (typeof ROLES)[number];

/** Who answers for an organisation. Its page shows it to everyone who is signed in. */
export type LegalNotice = {
  readonly entity: string;
  readonly address: string;
  readonly contact: string;
};
/** What proves a website: `code`, and nothing else, in the file at the address `file`. */
export type WebsiteCode = {
  readonly website: string;
  readonly file: string;
  readonly code: string;
};

export type OrganisationEntry = Entry<Role> & {
  /** Only the account's list says it: null unless the account is the last owner. */
  readonly onAccountDeletion?: OnAccountDeletion | null;
};
export type Organisation = OrganisationEntry & {
  readonly description: string;
  readonly legalNotice: LegalNotice | null;
  readonly website: string | null;
  /** When its website was verified, in seconds since the Unix epoch. The page is public since then, unless a moderator removed it. */
  readonly verifiedAt: number | null;
  /** Whether a moderator's decision removed the public page, which then only members see. */
  readonly pageRemoved: boolean;
};
/** Whether everyone who is signed in reads the page now. */
export const isPublic = ({ verifiedAt, pageRemoved }: Organisation) =>
  verifiedAt !== null && !pageRemoved;

/** What everyone who is signed in sees of a verified organisation. */
export type PublicPage = {
  readonly name: string;
  readonly description: string;
  readonly legalNotice: LegalNotice;
  /** `https://` and a host name in ASCII, so a name in other letters shows its `xn--` form. */
  readonly website: string;
  readonly verifiedAt: number;
};
/** A match of the search: an organisation everyone who is signed in can open. */
export type FoundOrganisation = {
  readonly id: string;
  readonly name: string;
  readonly website: string;
};
export interface OrganisationsApi extends PagesApi<Role, OrganisationEntry, Organisation> {
  /** Reads the public page. One that is not public is gone, also for a member. */
  readPublicPage(id: string): Promise<Outcome<PublicPage>>;
  /**
   * One page of the public pages whose name matches `query`, the newest
   * verification first. Unsigned: the hub does not learn who searched.
   */
  search(
    query: string,
    cursor: string | null,
    signal: AbortSignal,
  ): Promise<Outcome<Page<FoundOrganisation>>>;
  /** Sets the name and the description, unless others than `replaced` stand. A public page stays public. */
  setWords(id: string, words: Words, replaced: Words): Promise<Outcome<Organisation>>;
  /** Ends the organisation for everyone. Doing it twice is safe. */
  delete(id: string): Promise<Outcome<null>>;
  setLegalNotice(id: string, notice: LegalNotice): Promise<Outcome<Organisation>>;
  /** Names the website. The one it has keeps its code; another one ends the verification. */
  setWebsite(id: string, website: string): Promise<Outcome<WebsiteCode>>;
  /** Has the hub look for the code on the website. It succeeds only where the hub found it. */
  checkWebsite(id: string): Promise<Outcome<Organisation>>;
}

/** The last label starts with a letter, or a browser reads the host as an IP address and may write it differently. */
const WEBSITE = /^https:\/\/([a-z0-9-]+\.)+[a-z][a-z0-9-]*$/;

const failed = (problem: Problem) => ({ ok: false, problem }) as const;

/** The hub tells members alone of a removal, by the cases that decided it. */
const removed = ({ removed_by_cases }: Pick<SentPage, "removed_by_cases">) =>
  (removed_by_cases ?? []).length > 0;

const wordsOf = ({ name, description }: Words): Words => ({ name, description });

const entryOf = ({ id, name, on_account_deletion }: SentEntry, role: Role): OrganisationEntry => ({
  id,
  name,
  role,
  onAccountDeletion: on_account_deletion ?? null,
});

const pageOf = (sent: SentPage & SentEntry, role: Role): Organisation => ({
  id: sent.id,
  name: sent.name,
  role,
  description: sent.description,
  legalNotice: sent.legal_notice ?? null,
  website: sent.website ?? null,
  verifiedAt: sent.verified_at ?? null,
  pageRemoved: removed(sent),
});

export function organisationsApi(hub: ApiClient): OrganisationsApi {
  const changed = (answer: Parameters<typeof pageFrom>[0]) =>
    pageFrom(answer, "organisation", ROLES, pageOf);
  return {
    ...pagesApi(hub, "organisation", ROLES, entryOf, pageOf),
    readPublicPage: async (id) => {
      const gone = failed({ kind: "organisation", code: "not_found" });
      if (!isPageId(id)) return gone;
      const answer = await hub.get("/organisations/{id}", { path: { id } });
      if (!answer.ok) return failed(problemOf(answer.error, "organisation"));
      const { name, description, website, verified_at, legal_notice } = answer.data;
      if (typeof verified_at !== "number" || removed(answer.data)) return gone;
      if (!legal_notice || !website || !WEBSITE.test(website))
        return failed({ kind: "unexpected" });
      const page = {
        name,
        description,
        website,
        verifiedAt: verified_at,
        legalNotice: legal_notice,
      };
      return { ok: true, value: page };
    },
    search: async (query, cursor, signal) => {
      const answer = await hub.get("/organisations/search", {
        query: { q: query, ...(cursor !== null && { cursor }) },
        signal,
      });
      if (!answer.ok) return failed(searchProblemOf(answer.error));
      const { organisations: items, next_cursor } = answer.data;
      if (!items.every(({ id, name, website }) => isPageId(id) && name && WEBSITE.test(website)))
        return failed({ kind: "unexpected" });
      return { ok: true, value: { items, nextCursor: next_cursor ?? null } };
    },
    setWords: async (id, words, replaced) =>
      changed(
        await hub.put("/organisations/{id}", {
          path: { id },
          body: { ...wordsOf(words), replaces: wordsOf(replaced) },
        }),
      ),
    delete: async (id) => {
      const answer = await hub.delete("/organisations/{id}", { path: { id } });
      return answer.ok
        ? { ok: true, value: null }
        : failed(problemOf(answer.error, "organisation"));
    },
    setLegalNotice: async (id, notice) =>
      changed(await hub.put("/organisations/{id}/legal-notice", { path: { id }, body: notice })),
    setWebsite: async (id, website) => {
      const answer = await hub.put("/organisations/{id}/website", {
        path: { id },
        body: { website },
      });
      return answer.ok
        ? { ok: true, value: answer.data }
        : failed(problemOf(answer.error, "organisation"));
    },
    checkWebsite: async (id) =>
      changed(await hub.post("/organisations/{id}/website/check", { path: { id } })),
  };
}
