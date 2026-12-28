import type { ApiClient, components } from "@whitespace/api-client";
import {
  type Entry,
  isDown,
  isPageId,
  isRemoved,
  managesPage,
  type OnAccountDeletion,
  type PagesApi,
  type Pictured,
  type PublicWords,
  pageFrom,
  pagesApi,
  type SentEntry,
  type SentPage,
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
/**
 * What proves a website: `code`, and nothing else, in the file at the address
 * `file` or in the TXT record with the name `record`.
 */
export type WebsiteCode = {
  readonly website: string;
  readonly file: string;
  readonly record: string;
  readonly code: string;
};

export type OrganisationEntry = Entry<Role> & {
  /** Only the account's list says it: null unless the account is the last owner. */
  readonly onAccountDeletion?: OnAccountDeletion | null;
  /** Whether the account hides its membership from everyone but the owners and admins. */
  readonly hidden: boolean;
};
export type Organisation = OrganisationEntry &
  Pictured & {
    readonly description: string;
    readonly links: readonly string[];
    readonly legalNotice: LegalNotice | null;
    readonly website: string | null;
    /** When its website was verified, in seconds since the Unix epoch. The page is public since then, unless `pageDown`. */
    readonly verifiedAt: number | null;
    /** Whether a moderator's decision removed the public page, which then only members see. */
    readonly pageRemoved: boolean;
    /** Whether only members see the page for now though its website is verified: always while `pageRemoved`. */
    readonly pageDown: boolean;
  };
/** Whether everyone who is signed in reads the page now. */
export const isPublic = ({ verifiedAt, pageDown }: Organisation) =>
  verifiedAt !== null && !pageDown;

/** What everyone who is signed in sees of a verified organisation. */
export type PublicPage = PublicWords & {
  readonly legalNotice: LegalNotice;
  /** `https://` and a host name in ASCII, so a name in other letters shows its `xn--` form. */
  readonly website: string;
  readonly verifiedAt: number;
  /** The account's own, or null for somebody who is no member. */
  readonly role: Role | null;
};
/** What names an organisation that everyone who is signed in can open. */
export type FoundOrganisation = {
  readonly id: string;
  readonly name: string;
  readonly website: string;
  readonly picture?: string | null;
};
export interface OrganisationsApi extends PagesApi<Role, OrganisationEntry, Organisation> {
  /** Reads the public page. One that is not public is gone, also for a member. */
  readPublicPage(id: string): Promise<Outcome<PublicPage>>;
  /** What names one with a public page. Unsigned: the hub does not learn whose post or story somebody reads. */
  readFound(id: string): Promise<Outcome<FoundOrganisation>>;
  /**
   * One page of the public pages whose name matches `query`, the newest
   * verification first. Unsigned: the hub does not learn who searched.
   */
  search(
    query: string,
    cursor: string | null,
    signal: AbortSignal,
  ): Promise<Outcome<Page<FoundOrganisation>>>;
  /** One page of the accounts of the members the public page shows, newest first. */
  readShownMembers(id: string, cursor: string | null): Promise<Outcome<Page<string>>>;
  /** One page of the organisations a person shows on their profile, newest membership first. */
  readShownBy(account: string, cursor: string | null): Promise<Outcome<Page<FoundOrganisation>>>;
  /** Hides the account's own membership, or shows it again. Doing it twice is safe. */
  setHidden(id: string, hidden: boolean): Promise<Outcome<null>>;
  /** Ends the organisation for everyone. Doing it twice is safe. */
  delete(id: string): Promise<Outcome<null>>;
  setLegalNotice(id: string, notice: LegalNotice): Promise<Outcome<Organisation>>;
  /** Names the website. The one it has keeps its code; another one ends the verification. */
  setWebsite(id: string, website: string): Promise<Outcome<WebsiteCode>>;
  /** Has the hub look for the code on the website. It succeeds only where the hub found it. */
  checkWebsite(id: string): Promise<Outcome<Organisation>>;
  /** Takes the page off the public. The website and its code stay, so a check brings it back. Doing it twice is safe. */
  endVerification(id: string): Promise<Outcome<Organisation>>;
}

/** The last label starts with a letter, or a browser reads the host as an IP address and may write it differently. */
const WEBSITE = /^https:\/\/([a-z0-9-]+\.)+[a-z][a-z0-9-]*$/;

const failed = (problem: Problem) => ({ ok: false, problem }) as const;

const entryOf = (
  { id, name, on_account_deletion, hidden }: SentEntry,
  role: Role,
): OrganisationEntry => ({
  id,
  name,
  role,
  onAccountDeletion: on_account_deletion ?? null,
  hidden: hidden === true,
});

const pageOf = (sent: SentPage & SentEntry, role: Role): Organisation => ({
  id: sent.id,
  name: sent.name,
  role,
  description: sent.description,
  links: sent.links ?? [],
  picture: sent.picture ?? null,
  legalNotice: sent.legal_notice ?? null,
  // Whatever the hub sends, a screen can take it apart.
  website: sent.website && WEBSITE.test(sent.website) ? sent.website : null,
  verifiedAt: sent.verified_at ?? null,
  pageRemoved: isRemoved(sent),
  pageDown: isDown(sent),
  hidden: sent.hidden === true,
});

const canShow = ({ id, name, website }: FoundOrganisation) =>
  isPageId(id) && name !== "" && WEBSITE.test(website);

/** Organisations with a public page, each with an address the app can show. */
const foundFrom = ({
  organisations: items,
  next_cursor,
}: components["schemas"]["FoundPage"]): Outcome<Page<FoundOrganisation>> =>
  items.every(canShow)
    ? { ok: true, value: { items, nextCursor: next_cursor ?? null } }
    : failed({ kind: "unexpected" });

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
      const { name, description, links = [], picture = null } = answer.data;
      const { website, verified_at, legal_notice } = answer.data;
      if (typeof verified_at !== "number" || isDown(answer.data)) return gone;
      if (!legal_notice || !website || !WEBSITE.test(website))
        return failed({ kind: "unexpected" });
      const page = {
        name,
        description,
        links,
        picture,
        website,
        verifiedAt: verified_at,
        legalNotice: legal_notice,
        manages: managesPage(answer.data),
        role: ROLES.find((role) => role === answer.data.role) ?? null,
      };
      return { ok: true, value: page };
    },
    readFound: async (id) => {
      const answer = await hub.get("/organisations/{id}/page", { path: { id } });
      if (!answer.ok) return failed(problemOf(answer.error, "organisation"));
      return answer.data.id === id && canShow(answer.data)
        ? { ok: true, value: answer.data }
        : failed({ kind: "unexpected" });
    },
    search: async (query, cursor, signal) => {
      const answer = await hub.get("/organisations/search", {
        query: { q: query, ...(cursor !== null && { cursor }) },
        signal,
      });
      return answer.ok ? foundFrom(answer.data) : failed(searchProblemOf(answer.error));
    },
    readShownMembers: async (id, cursor) => {
      const answer = await hub.get("/organisations/{id}/shown-members", {
        path: { id },
        query: cursor === null ? {} : { cursor },
      });
      if (!answer.ok) return failed(problemOf(answer.error, "organisation"));
      const { members, next_cursor } = answer.data;
      const items = members.map(({ account }) => account);
      return { ok: true, value: { items, nextCursor: next_cursor ?? null } };
    },
    readShownBy: async (account, cursor) => {
      const answer = await hub.get("/organisations/of/{account}", {
        path: { account },
        query: cursor === null ? {} : { cursor },
      });
      return answer.ok ? foundFrom(answer.data) : failed(problemOf(answer.error, "organisation"));
    },
    setHidden: async (id, hidden) => {
      const answer = await hub.put("/organisations/{id}/membership", {
        path: { id },
        body: { hidden },
      });
      return answer.ok
        ? { ok: true, value: null }
        : failed(problemOf(answer.error, "organisation"));
    },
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
    endVerification: async (id) =>
      changed(await hub.delete("/organisations/{id}/website/verification", { path: { id } })),
  };
}
