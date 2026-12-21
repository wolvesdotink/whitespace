// A page of the statements of reasons about this account's content, each
// with the removed post it is about, read and verified with the page.

import type { AccountApi, Outcome, Post, Statement } from "../session/controller";
import type { Problem } from "../session/problems";
import { inBatches } from "../state/accountStores";
import type { Page } from "../state/pagedList";
import { removedPost } from "./sentences";

/** The post a statement is about, as far as this device could read it. */
export type PostOfStatement =
  /** Verified, not verified or not shown by this version, as `Post` says. */
  | { readonly kind: "read"; readonly post: Post; readonly delisted: readonly string[] }
  /** The hub no longer serves it, or has no route for it. The statement stands. */
  | { readonly kind: "gone" }
  | { readonly kind: "failed"; readonly problem: Problem }
  /**
   * Nothing to read: the statement names content of a kind this version
   * cannot read, or a removal that was reversed, whose post the hub no
   * longer serves as withheld (moderation protocol section 8.4).
   */
  | { readonly kind: "none" };

export type StatementEntry = {
  /** The case id. */
  readonly id: string;
  readonly statement: Statement;
  readonly post: PostOfStatement;
};

/**
 * How many posts one page reads at once. The hub's `account_read` budget
 * (root README, "Rate limits") lets an account send 120 at once and two a
 * second after, shared with every other read of its own records.
 */
const READS_AT_ONCE = 4;

function postIdOf(statement: Statement): string | null {
  const withheld = removedPost(statement) && (statement.reversed_at ?? null) === null;
  return withheld ? statement.content.post_id : null;
}

/** Reads one page of statements, then the post of each, a few at once. */
export async function readStatementsPage(
  api: AccountApi,
  cursor: string | null,
): Promise<Outcome<Page<StatementEntry>>> {
  const answer = await api.readStatements(cursor);
  if (!answer.ok) return answer;
  const { statements, nextCursor } = answer.value;
  const posts = new Map<string, PostOfStatement>();
  const ids = statements.flatMap((statement) => postIdOf(statement) ?? []);
  await inBatches([...new Set(ids)], READS_AT_ONCE, async (postId) => {
    const read = await api.readWithheldPost(postId);
    posts.set(
      postId,
      !read.ok
        ? { kind: "failed", problem: read.problem }
        : read.value === null
          ? { kind: "gone" }
          : { kind: "read", ...read.value },
    );
  });
  const items = statements.map((statement): StatementEntry => {
    const postId = postIdOf(statement);
    const post: PostOfStatement =
      postId === null
        ? { kind: "none" }
        : (posts.get(postId) ?? { kind: "failed", problem: { kind: "unexpected" } });
    return { id: statement.case_id, statement, post };
  });
  return { ok: true, value: { items, nextCursor } };
}
