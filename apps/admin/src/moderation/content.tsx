// What a case names, on the case screen: the reads of its post and its
// comment, each verified, and the panels that show them. Their strings are
// other people's words, shown as plain text and kept in state only.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  directoryAddresses,
  downloadImage,
  imagesOf,
  loadCrypto,
  type PostRead,
  readPost,
  type StaffClient,
  type ViewerState,
} from "@whitespace/crypto";
import { webDecoder } from "@whitespace/crypto/web-decoder";
import { Notice, Panel, Text, useTheme } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { Hub } from "../device/hub";
import { useText } from "../i18n";
import { openImage } from "./images";
import { type ImageFrames, type Open, PostImages } from "./PostImages";
import {
  appealCommentNotice,
  authorOf,
  type CaseView,
  type CommentShown,
  closed,
  commentSentence,
  commentShown,
  plain,
  postNotice,
  postParts,
  reversedOf,
  when,
  word,
} from "./words";

/**
 * Text from the hub under a label of the app's own, so it cannot pose as
 * the app's words. React renders it as a text node, never as markup or a
 * link; `plain` shows its hidden characters; react-native-web sets the
 * element's direction to `auto`, which isolates it from the text around
 * it, and wraps a word longer than the line.
 */
export function Quoted({ label, text }: { label: string; text: string }) {
  return (
    <View>
      <Text variant="caption" tone="muted">
        {label}
      </Text>
      <Text>{plain(text)}</Text>
    </View>
  );
}

/** The post's read and how to open its images: both `null` while the read runs. */
type PostState = { readonly read: PostRead | null; readonly open: Open | null };

/** A fetch that bypasses the browser's HTTP cache, for every read of a case's content. */
const noStore: FetchFunction = (input, init) => fetch(input, { ...init, cache: "no-store" });

/**
 * The post `postId` the case names, or the post its comment stands under,
 * read through the public route, unsigned, and verified as the post of
 * `author`, or with `author` null as the post of the account it names
 * itself; nothing is read for a `postId` of `null`. The viewer state that verified it also checks
 * the provider entries its images are fetched by, so it lives as long as
 * the case screen. Every read bypasses the browser's HTTP cache: the
 * author's root key is cacheable for hours and its address names the
 * author, and an image's bytes are the moderator's to see and drop.
 */
export function usePost(
  hub: Hub,
  postId: string | null,
  author: string | null,
  reversed: boolean,
): PostState {
  const [state, setState] = useState<PostState>({ read: null, open: null });
  // A reversal serves the post again, or removes it, so the screen reads it again.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `reversed` starts a new read.
  useEffect(() => {
    if (postId === null) return;
    const abort = new AbortController();
    let viewer: ViewerState | null = null;
    const run = async (): Promise<PostState> => {
      const crypto = await loadCrypto();
      viewer = crypto.createViewerState(hub.rootKey);
      const client = createApiClient({ baseUrl: hub.baseUrl, fetch: noStore });
      const read = await readPost({ client, viewer, postId, author, signal: abort.signal });
      const deps = {
        download: (image, addresses, signal) =>
          downloadImage({ crypto, image, addresses, signal, fetch: noStore }),
        addresses: directoryAddresses(client, viewer),
        origin: new URL(hub.baseUrl).origin,
        decode: webDecoder,
        types: crypto.hubImageTypes(),
      } satisfies Parameters<typeof openImage>[0];
      return { read, open: (image, signal) => openImage(deps, image, signal) };
    };
    void run().then((next) => {
      if (!abort.signal.aborted) setState(next);
    });
    return () => {
      abort.abort();
      viewer?.dispose();
    };
  }, [hub, postId, author, reversed]);
  return state;
}

export function ReportedPost({
  view,
  post,
  frames,
  heading,
  author,
}: {
  view: CaseView;
  post: PostRead | null;
  frames: ImageFrames;
  /** The reported post, or the post a reported comment stands under. */
  heading: "case.post" | "case.comment_post";
  /** The author's account as `authorOf` gives it, or `null` while the post has not verified. */
  author: string | null;
}) {
  const t = useText();
  const theme = useTheme();
  // A comment's case decides about the comment: its decision says nothing
  // of why the post the comment stands under is not served.
  const decided = heading === "case.post";
  const notice =
    post === null
      ? null
      : postNotice(post, decided ? (view.decision ?? null) : null, decided && reversedOf(view));
  const { texts, unsupported } = postParts(post?.kind === "verified" ? post.post.blocks : []);
  const images = post?.kind === "verified" ? imagesOf(post.post) : [];
  return (
    <>
      <Text variant="title" level={2}>
        {t(heading)}
      </Text>
      <Panel>
        {heading === "case.comment_post" && (
          <Text variant="caption" tone="muted">
            {t("case.comment_post_context")}
          </Text>
        )}
        {author !== null && <Text>{t("case.author", { author })}</Text>}
        {post === null && <Text>{t("loading")}</Text>}
        {notice !== null && <Notice text={t(notice)} />}
        {texts.length > 0 && (
          <View>
            <Text variant="caption" tone="muted">
              {t("case.post_text")}
            </Text>
            <View testID="post-text" style={{ gap: theme.space.sm }}>
              {texts.map((text, index) => (
                // biome-ignore lint/suspicious/noArrayIndexKey: the blocks of a verified post never change order.
                <Text key={index}>{plain(text)}</Text>
              ))}
            </View>
          </View>
        )}
        {images.length > 0 && <PostImages images={images} frames={frames} />}
        {unsupported > 0 && <Text>{t("case.post_unsupported", { count: unsupported })}</Text>}
      </Panel>
    </>
  );
}

/** What shows of a comment case's comment, and how to read it again after a failed read. */
interface CommentRead {
  /** `null` while the read runs. */
  readonly shown: CommentShown | null;
  readonly retry: () => void;
}

/**
 * The reported comment of `view`, a comment case, through the hub's staff
 * read, signed, and verified as the case's comment with a viewer state of
 * its own; nothing is read for a `view` of `null`. It is read when the
 * case opens, again after a complaint's reversal (`reversed`), which
 * serves the comment again or removes it, and on "Try again" after a
 * failed read. The hub writes each read to the staff log as `case_read`.
 */
export function useComment(
  client: StaffClient,
  hub: Hub,
  view: CaseView | null,
  reversed: boolean,
): CommentRead {
  const caseId = view?.case_id ?? null;
  const postId = view?.content.post_id ?? null;
  const commentId = view?.content.comment_id ?? null;
  const writer = view?.content.author ?? null;
  const [shown, setShown] = useState<CommentShown | null>(null);
  const [attempt, setAttempt] = useState(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `reversed` and `attempt` start a new read.
  useEffect(() => {
    if (caseId === null || postId === null || commentId == null) return;
    const abort = new AbortController();
    let viewer: ViewerState | null = null;
    setShown(null);
    const run = async () => {
      const crypto = await loadCrypto();
      const state = crypto.createViewerState(hub.rootKey);
      viewer = state;
      const directory = createApiClient({ baseUrl: hub.baseUrl, fetch: noStore });
      const { signal } = abort;
      return client.caseComment({
        caseId,
        postId,
        commentId,
        writer,
        viewer: state,
        directory,
        signal,
      });
    };
    void run().then((read) => {
      if (!abort.signal.aborted) setShown(commentShown(read));
    });
    return () => {
      abort.abort();
      viewer?.dispose();
    };
  }, [client, hub, caseId, postId, commentId, writer, reversed, attempt]);
  return { shown, retry: () => setAttempt((n) => n + 1) };
}

/**
 * The reported comment as the hub's staff read gave it: its text with the
 * hub's state, or why it shows none.
 */
export function ReportedComment({
  view,
  comment,
  appeal,
}: {
  view: CaseView;
  comment: CommentRead;
  appeal: boolean;
}) {
  const t = useText();
  const intl = useIntl();
  const { shown } = comment;
  const reasonText =
    shown?.kind === "text" && shown.reason !== null ? word(t, "reason", shown.reason) : null;
  const cannotPublish = appeal && !closed(view) ? appealCommentNotice(shown) : null;
  return (
    <>
      <Text variant="title" level={2}>
        {t(appeal ? "case.appeal_comment" : "case.comment")}
      </Text>
      <Panel>
        <Text>{t("case.writer", { author: authorOf(view.content) })}</Text>
        {shown === null && <Text>{t("loading")}</Text>}
        {shown?.kind === "text" && (
          <>
            <Quoted label={t("case.comment_text")} text={shown.comment.comment.text} />
            {shown.comment.publishedAt > 0 && (
              <Text>
                {t("case.comment_published", { published: when(intl, shown.comment.publishedAt) })}
              </Text>
            )}
            {appeal && reasonText !== null && (
              <Text>{t("case.appeal_reason", { verdict: shown.state, reason: reasonText })}</Text>
            )}
            <Text>{t(...commentSentence(shown))}</Text>
          </>
        )}
        {shown !== null && shown.kind !== "text" && (
          <Notice
            text={t(...commentSentence(shown))}
            {...(shown.kind === "failed" && {
              action: { label: t("moderation.retry"), onPress: comment.retry },
            })}
          />
        )}
        {cannotPublish !== null && <Notice text={t(...cannotPublish)} />}
      </Panel>
    </>
  );
}
