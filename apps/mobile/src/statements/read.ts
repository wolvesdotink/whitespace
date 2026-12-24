// A page of the statements of reasons about this account's content, each
// with the removed post or comment it is about, read and checked with the
// page.

import type { AccountApi, Outcome, Post, Statement, WithheldComment } from "../session/controller";
import type { Problem } from "../session/problems";
import { inBatches } from "../state/accountStores";
import { newestFirst, type Page } from "../state/pagedList";
import { removedContent } from "./sentences";

/** The content a statement is about, as far as this device could read it. */
export type ContentOfStatement =
  /** Verified or not, as `Post` says. */
  | { readonly kind: "post"; readonly post: Post; readonly delisted: readonly string[] }
  /** Verified or not, as `WithheldComment` says. */
  | { readonly kind: "comment"; readonly comment: WithheldComment }
  /** The hub no longer serves it, or has no route for it. The statement stands. */
  | { readonly kind: "gone" }
  | { readonly kind: "failed"; readonly problem: Problem }
  /**
   * Nothing to read: the statement names a story, which the hub serves to
   * its author no more, a profile, an organisation, a project or a request to
   * work together, whose words it holds itself, content of a kind this version cannot read, or a removal that was
   * reversed, whose content the hub no longer serves as withheld (moderation protocol section 8.4).
   */
  | { readonly kind: "none" };

export type StatementEntry = {
  /** The case id. */
  readonly id: string;
  readonly statement: Statement;
  readonly content: ContentOfStatement;
};

/**
 * How many posts and comments one page reads at once. The hub's
 * `account_read` budget (root README, "Rate limits") lets an account send
 * 120 at once and two a second after, shared with every other read of its
 * own records.
 */
const READS_AT_ONCE = 4;

/** The withheld content a statement names, to read. */
type Withheld = { readonly kind: "post" | "comment"; readonly id: string };

/** What a statement names to read; null for none. */
function withheldOf(statement: Statement): Withheld | null {
  if ((statement.reversed_at ?? null) !== null) return null;
  const kind = removedContent(statement);
  // The hub serves a withheld story to nobody but its case's staff, and the
  // statement about a profile, a page or a request holds its words.
  if (kind !== "post" && kind !== "comment") return null;
  const id = kind === "post" ? statement.content.post_id : statement.content.comment_id;
  return id == null ? null : { kind, id };
}

const keyOf = ({ kind, id }: Withheld) => `${kind}:${id}`;

async function readWithheld(
  api: AccountApi,
  { kind, id }: Withheld,
  organisation: string | undefined,
): Promise<ContentOfStatement> {
  const read =
    kind === "post"
      ? await api.readWithheldPost(id, organisation)
      : await api.readWithheldComment(id);
  if (!read.ok) return { kind: "failed", problem: read.problem };
  if (read.value === null) return { kind: "gone" };
  return "kind" in read.value
    ? { kind: "comment", comment: read.value }
    : { kind: "post", ...read.value };
}

/**
 * Reads one page of statements about posts, comments, stories, the profile,
 * organisations, projects and requests to work together, as one list in the
 * hub's order, newest first and by case id within a second; then the content of each that is still withheld, a few
 * at once. The statement about a profile, a page or a request holds its words,
 * so there is nothing to read. With `organisation`, those about it.
 */
export async function readStatementsPage(
  api: AccountApi,
  cursor: string | null,
  organisation?: string,
): Promise<Outcome<Page<StatementEntry>>> {
  const answer = await api.readStatements(cursor, organisation);
  if (!answer.ok) return answer;
  const {
    statements,
    commentStatements,
    storyStatements,
    profileStatements,
    organisationStatements,
    projectStatements,
    requestStatements,
    nextCursor,
  } = answer.value;
  const merged = newestFirst(
    [
      statements,
      commentStatements,
      storyStatements,
      profileStatements,
      organisationStatements,
      projectStatements,
      requestStatements,
    ],
    (statement) => statement.decided_at,
    (statement) => statement.case_id,
  );
  const toRead = new Map<string, Withheld>();
  for (const statement of merged) {
    const withheld = withheldOf(statement);
    if (withheld !== null) toRead.set(keyOf(withheld), withheld);
  }
  const contents = new Map<string, ContentOfStatement>();
  await inBatches([...toRead], READS_AT_ONCE, async ([key, withheld]) => {
    contents.set(key, await readWithheld(api, withheld, organisation));
  });
  const items = merged.map((statement): StatementEntry => {
    const withheld = withheldOf(statement);
    const content: ContentOfStatement =
      withheld === null
        ? { kind: "none" }
        : (contents.get(keyOf(withheld)) ?? { kind: "failed", problem: { kind: "unexpected" } });
    return { id: statement.case_id, statement, content };
  });
  return { ok: true, value: { items, nextCursor } };
}
