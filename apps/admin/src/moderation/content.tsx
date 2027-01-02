// What a case names, on the case screen: the staff reads of its post, its
// comment and its story, each verified, and of its profile or its
// organisation, which nothing signs, and the panels that show them. Their
// strings are other people's words, shown as plain text and kept in state only.

import {
  type ApiClient,
  createApiClient,
  type FetchFunction,
  type ReadingPasses,
} from "@whitespace/api-client";
import {
  type CasePostRead,
  directoryAddresses,
  downloadImage,
  imagesOf,
  loadCrypto,
  type PostRead,
  readPost,
  type StaffClient,
  storyImageOf,
  type VerifiedImage,
  type ViewerState,
} from "@whitespace/crypto";
import type { LoadObject } from "@whitespace/crypto/feed";
import { webDecoder } from "@whitespace/crypto/web-decoder";
import { Notice, Panel, Text, useTheme } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { Hub } from "../device/hub";
import { useText } from "../i18n";
import { openImage, openPhoto, openPicture } from "./images";
import { type ImageFrames, type Open, PhotoOfMessage, PostImages } from "./PostImages";
import { PostRecording, type PostRecordingProps } from "./PostRecording";
import {
  accountOf,
  answersOf,
  appealCommentNotice,
  authorOf,
  type CaseView,
  type CommentShown,
  changedOf,
  closed,
  commentSentence,
  commentShown,
  fieldValues,
  heldOr,
  type MessagesShown,
  messagesShown,
  type PageKind,
  type PageShown,
  type PageWords,
  type Pictures,
  type ProfileShown,
  type ProfileWords,
  pageRows,
  pageShown,
  plain,
  postNotice,
  postParts,
  profileSentence,
  profileShown,
  type RequestShown,
  requestRows,
  requestShown,
  type StoryShown,
  storySentence,
  storyShown,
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

/** A fetch that bypasses the browser's HTTP cache, for every unsigned read of content. */
export const noStore: FetchFunction = (input, init) => fetch(input, { ...init, cache: "no-store" });

/** What a read of a case's content works with. */
interface Tools {
  /** Checks what the read verifies and the provider entries its images are fetched by. */
  readonly viewer: ViewerState;
  /** Reads the hub unsigned, past the browser's HTTP cache. */
  readonly client: ApiClient;
  readonly open: Open;
  readonly signal: AbortSignal;
}

/** The case whose images the hub's staff reads give, and who reads them. */
interface CaseImages {
  readonly staff: StaffClient;
  readonly caseId: string;
  /** The originals that a list of known pictures knows. */
  readonly known: ReadonlySet<string>;
}

/**
 * Runs `read` with a viewer state of its own and hands `land` its answer,
 * unless it was stopped before. Answers how to stop it, which also drops
 * the viewer state, so `open` and `load`, which fetches a piece of a video or
 * a sound, work until then. Both ask the hub for what `ofCase` names, if
 * given, and else the providers.
 */
export function readContent<T>(
  hub: Hub,
  read: (tools: Tools) => Promise<T>,
  land: (answer: T, open: Open, load: LoadObject) => void,
  readingPasses?: ReadingPasses,
  ofCase?: CaseImages,
): () => void {
  const abort = new AbortController();
  let viewer: ViewerState | null = null;
  const run = async () => {
    const crypto = await loadCrypto();
    viewer = crypto.createViewerState(hub.rootKey);
    const client = createApiClient({
      baseUrl: hub.baseUrl,
      fetch: noStore,
      ...(readingPasses !== undefined && { readingPasses }),
    });
    const { origin } = new URL(hub.baseUrl);
    const deps = {
      download: (image, addresses, signal) =>
        downloadImage({
          crypto,
          image,
          addresses,
          signal,
          fetch: ofCase
            ? (_, init) =>
                ofCase.staff.caseImage(
                  ofCase.caseId,
                  image.original,
                  init.signal ?? signal,
                  ofCase.known.has(image.original),
                )
            : noStore,
        }),
      ...(ofCase && {
        known: ofCase.known,
        preview: (original, signal) =>
          ofCase.staff.casePreview(ofCase.caseId, original, signal, ofCase.known.has(original)),
      }),
      addresses: ofCase ? async () => [origin] : directoryAddresses(client, viewer),
      origin,
      decode: webDecoder,
      types: [...crypto.hubImageTypes(), "image/avif"],
    } satisfies Parameters<typeof openImage>[0];
    const open: Open = (image, signal) => openImage(deps, image, signal);
    const answer = await read({ viewer, client, open, signal: abort.signal });
    // The hub answers a case's pieces itself, so where a provider keeps them does not count.
    const load: LoadObject = ({ contentId: original, size }, signal) =>
      deps.download({ original, size, mediaType: null, locations: [""] }, deps.addresses, signal);
    if (!abort.signal.aborted) land(answer, open, load);
  };
  void run();
  return () => {
    abort.abort();
    viewer?.dispose();
  };
}

/**
 * The post `postId` a reported comment stands under, read through the public
 * route, unsigned with the staff's reading pass, and verified as the post of
 * the account it names itself; nothing is read for a `postId` of `null`. The
 * viewer state that verified it also checks the provider entries its images are fetched by, so it lives as
 * long as the case screen. Every read bypasses the browser's HTTP cache: the
 * author's root key is cacheable for hours and its address names the
 * author, and an image's bytes are the moderator's to see and drop.
 */
export function usePostUnder(
  staff: StaffClient,
  hub: Hub,
  postId: string | null,
): Reading<PostRead> {
  const [state, setState] = useState<Reading<PostRead>>(UNREAD);
  useEffect(() => {
    if (postId === null) return;
    return readContent(
      hub,
      ({ client, viewer, signal }) =>
        readPost({ client, viewer, postId, signal, cameBack: "shown" }),
      (shown, open, load) => setState({ shown, open, load }),
      staff.readingPasses,
    );
  }, [staff, hub, postId]);
  return state;
}

/**
 * What everybody who reads something of an account is told for 90 days after it
 * got a new key by email, or nothing.
 */
export function CameBack({ content }: { content: { readonly cameBackAt: number | null } }) {
  const t = useText();
  const intl = useIntl();
  const { cameBackAt } = content;
  if (cameBackAt === null) return null;
  return <Text>{t("case.came_back", { date: when(intl, cameBackAt) })}</Text>;
}

/** What plays the videos and recordings of a post, or the video of a story. */
interface Playing {
  readonly content: PostRecordingProps["content"];
  readonly delisted: ReadonlySet<string>;
  readonly onPlays: (place: number) => void;
}

/**
 * The post a case is about, with what the hub's staff read says of its
 * `state`, or, with a `state` of `null`, the post a reported comment stands
 * under. `retry` reads it again after a failed read.
 */
export function ReportedPost({
  post,
  state,
  topic,
  area,
  markedAsAd,
  paidBy,
  outdated = false,
  frames,
  playing,
  heading,
  author,
  retry,
}: {
  post: PostRead | null;
  state: string | null;
  topic?: string | undefined;
  /** The name of the place it is about. */
  area?: string | undefined;
  markedAsAd?: true | undefined;
  /** The organisation that paid for it, by id. */
  paidBy?: string | undefined;
  outdated?: boolean;
  frames: ImageFrames;
  /** What plays its videos and recordings. Without it they count as parts not shown. */
  playing?: Playing;
  /** The reported post, the post a reported comment stands under, or the one of a paid part. */
  heading: "case.post" | "case.comment_post" | "objections.live_post";
  /** The author's account as `accountOf` gives it, or `null` while the post has not verified. */
  author: string | null;
  retry?: () => void;
}) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const notice = post === null ? null : postNotice(post, state);
  const { texts, recordings, unsupported } = postParts(
    post?.kind === "verified" ? post.post.blocks : [],
  );
  const unshown = unsupported + (playing === undefined ? recordings.length : 0);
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
        {post?.kind === "verified" && <CameBack content={post.post} />}
        {post === null && <Text>{t("loading")}</Text>}
        {notice !== null && (
          <Notice
            text={t(notice)}
            {...(post?.kind === "failed" &&
              retry && { action: { label: t("moderation.retry"), onPress: retry } })}
          />
        )}
        {post?.kind === "verified" && (
          <Text>{t("case.post_published", { published: when(intl, post.post.publishedAt) })}</Text>
        )}
        {post?.kind === "verified" && state !== null && !outdated && (
          <Text>{t("case.post_state", { state })}</Text>
        )}
        {topic !== undefined && !outdated && <Text>{t("case.topic", { topic })}</Text>}
        {area !== undefined && !outdated && <Text>{t("case.area", { area })}</Text>}
        {/* Said both ways: a missing label can be what the report is about. */}
        {post?.kind === "verified" && (
          <Text>
            {t("case.advertising", { kind: "post", marked: `${post.post.paidPartnership}` })}
          </Text>
        )}
        {paidBy !== undefined && (
          <Text>{t("case.paid_by", { kind: "post", organisation: paidBy })}</Text>
        )}
        {markedAsAd && !outdated && <Text>{t("case.has_mark")}</Text>}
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
        {playing !== undefined &&
          recordings.map(({ block, place }, index) => (
            <PostRecording
              key={place}
              block={block}
              position={index + 1}
              count={recordings.length}
              content={playing.content}
              delisted={playing.delisted}
              onPlays={() => playing.onPlays(place)}
            />
          ))}
        {unshown > 0 && <Text>{t("case.post_unsupported", { count: unshown })}</Text>}
      </Panel>
    </>
  );
}

/** What a read of content shows, and how to open its images and load what plays: `null` while the read runs. */
interface Reading<S> {
  readonly shown: S | null;
  readonly open: Open | null;
  readonly load: LoadObject | null;
}

/** What shows of what a case names, and how to read it again after a failed read. */
interface CaseRead<S> extends Reading<S> {
  /** The originals that a list of known pictures knows. */
  readonly known: ReadonlySet<string>;
  /** Whether the case was decided after this read, so the state it names may be past. */
  readonly outdated: boolean;
  readonly retry: () => void;
}

/**
 * What the case `view` names, through a staff read of the hub, signed, and,
 * for signed content, verified as the case's; nothing is read for a `view` of `null`. It is
 * read when the case opens, whenever `turned` changes after that, and on "Try
 * again" after a failed read. For signed content and pages it turns with a
 * complaint's reversal, which serves the content again or removes it. The staff log gets a `case_read` for the
 * opening, and one for a read more than a minute later.
 */
function useCaseRead<S>(
  hub: Hub,
  view: CaseView | null,
  turned: boolean,
  read: (view: CaseView, tools: Tools) => Promise<S>,
  staff?: StaffClient,
): CaseRead<S> {
  const caseId = view?.case_id ?? null;
  const author = view?.content.author ?? null;
  const [state, setState] = useState<Reading<S>>(UNREAD);
  const [readOpen, setReadOpen] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const known = new Set(view?.known_images?.map(({ content_id }) => content_id));
  // biome-ignore lint/correctness/useExhaustiveDependencies: a case names one content, whose author alone can go; `turned` and `attempt` start a new read.
  useEffect(() => {
    if (view === null) return;
    setState(UNREAD);
    setReadOpen(!closed(view));
    return readContent(
      hub,
      (tools) => read(view, tools),
      (shown, open, load) => setState({ shown, open, load }),
      undefined,
      staff && {
        staff,
        caseId: view.case_id,
        known,
      },
    );
  }, [hub, caseId, author, turned, attempt]);
  const outdated = readOpen && view !== null && closed(view);
  return { ...state, known, outdated, retry: () => setAttempt((n) => n + 1) };
}

const UNREAD = { shown: null, open: null, load: null } as const;

/** The reported post of `view`, a post case, as `useCaseRead` reads it, its images too. */
export function usePost(
  staff: StaffClient,
  hub: Hub,
  view: CaseView | null,
  reversed: boolean,
): CaseRead<CasePostRead> {
  return useCaseRead(
    hub,
    view,
    reversed,
    ({ case_id, content }, { client, ...tools }) =>
      staff.casePost({
        ...tools,
        caseId: case_id,
        postId: content.post_id ?? "",
        author: content.author ?? null,
        directory: client,
      }),
    staff,
  );
}

/** The reported comment of `view`, a comment case, as `useCaseRead` reads it. */
export function useComment(
  staff: StaffClient,
  hub: Hub,
  view: CaseView | null,
  reversed: boolean,
): CaseRead<CommentShown> {
  return useCaseRead(hub, view, reversed, async ({ case_id, content }, { client, ...tools }) =>
    commentShown(
      await staff.caseComment({
        ...tools,
        caseId: case_id,
        postId: content.post_id ?? "",
        commentId: content.comment_id ?? "",
        writer: content.author ?? null,
        directory: client,
      }),
    ),
  );
}

/** The reported story of `view`, a story case, as `useCaseRead` reads it, its picture too. */
export function useStory(
  staff: StaffClient,
  hub: Hub,
  view: CaseView | null,
  reversed: boolean,
): CaseRead<StoryShown> {
  return useCaseRead(
    hub,
    view,
    reversed,
    async ({ case_id, content }, { client, ...tools }) =>
      storyShown(
        await staff.caseStory({
          ...tools,
          caseId: case_id,
          storyId: content.story_id ?? "",
          author: content.author ?? null,
          directory: client,
        }),
      ),
    staff,
  );
}

/** The reported profile of `view`, a profile case, as `useCaseRead` reads it. */
export function useProfile(
  staff: StaffClient,
  hub: Hub,
  view: CaseView | null,
  reversed: boolean,
): CaseRead<ProfileShown> {
  return useCaseRead(hub, view, reversed, async ({ case_id }, { signal }) =>
    profileShown(await staff.caseProfile(case_id, signal)),
  );
}

/** The reported page of `view`, the case of an organisation or a project, as `useCaseRead` reads it. */
export function usePage(
  staff: StaffClient,
  hub: Hub,
  view: CaseView | null,
  reversed: boolean,
): CaseRead<PageShown> {
  return useCaseRead(hub, view, reversed, async ({ case_id, content }, { signal }) =>
    pageShown(
      await (content.kind === "project"
        ? staff.caseProject(case_id, signal)
        : staff.caseOrganisation(case_id, signal)),
    ),
  );
}

/** The reported words of `view`, the case of a request to work together, as `useCaseRead` reads them. */
export function useRequest(
  staff: StaffClient,
  hub: Hub,
  view: CaseView | null,
  reversed: boolean,
): CaseRead<RequestShown> {
  return useCaseRead(hub, view, reversed, async ({ case_id }, { signal }) =>
    requestShown(await staff.caseRequest(case_id, signal)),
  );
}

/**
 * The reported messages of `view`, a case of messages, as `useCaseRead` reads
 * them, and again once the case closes: the decision names them by the order
 * the hub gives then, which a complaint's reversal elsewhere may have set.
 */
export function useMessages(
  staff: StaffClient,
  hub: Hub,
  view: CaseView | null,
): CaseRead<MessagesShown> {
  const caseId = view?.case_id ?? null;
  const turned = view !== null && closed(view);
  const read = useCaseRead(hub, view, turned, async ({ case_id }, { signal }) =>
    messagesShown(await staff.caseMessages(case_id, signal)),
  );
  // Not by the content id of the read's own `open`: the hub opens a photo that it keeps sealed.
  const open: Open | null =
    caseId === null
      ? null
      : ({ original, mediaType }, signal) => {
          const load = (stop: AbortSignal) => staff.caseMessagePhoto(caseId, original, stop);
          return openPhoto(webDecoder, load, mediaType ?? "", signal);
        };
  return { ...read, open };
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
  comment: CaseRead<CommentShown>;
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
        <Text>{t("case.writer", { author: accountOf(view) })}</Text>
        {shown === null && <Text>{t("loading")}</Text>}
        {shown?.kind === "text" && (
          <>
            <CameBack content={shown.comment.comment} />
            <Quoted label={t("case.comment_text")} text={shown.comment.comment.text} />
            {shown.comment.publishedAt > 0 && (
              <Text>
                {t("case.comment_published", { published: when(intl, shown.comment.publishedAt) })}
              </Text>
            )}
            {appeal && reasonText !== null && (
              <Text>{t("case.appeal_reason", { verdict: shown.state, reason: reasonText })}</Text>
            )}
            {!comment.outdated && <Text>{t(...commentSentence(shown))}</Text>}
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

/**
 * The reported story as the hub's staff read gave it: when it was
 * published and ends, its state, and its text, its picture or its video,
 * covered as a post's are; or why it shows none.
 */
export function ReportedStory({
  view,
  story,
  frames,
  playing,
}: {
  view: CaseView;
  story: CaseRead<StoryShown>;
  frames: ImageFrames;
  playing: Playing;
}) {
  const t = useText();
  const intl = useIntl();
  const { shown } = story;
  const image = shown?.kind === "story" ? storyImageOf(shown.story) : null;
  return (
    <>
      <Text variant="title" level={2}>
        {t("case.story")}
      </Text>
      <Panel>
        <Text>{t("case.author", { author: accountOf(view) })}</Text>
        {shown === null && <Text>{t("loading")}</Text>}
        {shown?.kind === "story" && (
          <>
            <CameBack content={shown.story} />
            <Text>
              {t("case.story_times", {
                published: when(intl, shown.story.publishedAt),
                ends: when(intl, shown.story.expiresAt),
              })}
            </Text>
            {!story.outdated && (
              <Text>{t("case.story_state", { state: heldOr(view, shown.state) })}</Text>
            )}
            <Text>
              {t("case.advertising", { kind: "story", marked: `${shown.story.paidPartnership}` })}
            </Text>
            {shown.paidBy !== undefined && (
              <Text>{t("case.paid_by", { kind: "story", organisation: shown.paidBy })}</Text>
            )}
            {shown.markedAsAd && !story.outdated && <Text>{t("case.has_mark")}</Text>}
            {shown.story.content.kind === "text" && (
              <Quoted label={t("case.story_text")} text={shown.story.content.text} />
            )}
            {image !== null && <PostImages images={[image]} frames={frames} />}
            {shown.story.content.kind === "video" && (
              <PostRecording
                block={shown.story.content}
                position={1}
                count={1}
                content={playing.content}
                delisted={playing.delisted}
                onPlays={() => playing.onPlays(0)}
              />
            )}
            {shown.story.words !== null && (
              <Quoted label={t("case.story_words")} text={shown.story.words.text} />
            )}
            {shown.story.hasMention && (
              <Text>{t("case.story_mention", { account: shown.story.mentioned ?? "gone" })}</Text>
            )}
          </>
        )}
        {shown !== null && shown.kind !== "story" && (
          <Notice
            text={t(...storySentence(shown))}
            {...(shown.kind === "failed" && {
              action: { label: t("moderation.retry"), onPress: story.retry },
            })}
          />
        )}
      </Panel>
    </>
  );
}

/**
 * The reported profile as the hub's staff read gave it: the words the case
 * is about, whether the profile shows, and what it says now when that
 * differs; or why it shows none.
 */
export function ReportedProfile({
  view,
  profile,
  frames,
}: {
  view: CaseView;
  profile: CaseRead<ProfileShown>;
  frames: ImageFrames;
}) {
  const t = useText();
  const { shown } = profile;
  const changed = shown?.kind === "profile" ? changedOf(shown) : null;
  return (
    <>
      <Text variant="title" level={2}>
        {t("case.profile")}
      </Text>
      <Panel>
        <Text>{t("case.account", { account: authorOf(view.content) })}</Text>
        {shown === null && <Text>{t("loading")}</Text>}
        {shown?.kind === "profile" && (
          <>
            <Words words={shown.reported} />
            <PagePictures
              pictures={{
                reported: shown.reported.picture ?? null,
                now: shown.now?.picture ?? null,
                removed: shown.withheld.includes("picture"),
              }}
              outdated={profile.outdated}
              frames={frames}
            />
            {!profile.outdated && <Text>{t(...profileSentence(shown))}</Text>}
            {!profile.outdated && shown.withheld.length > 0 && (
              <Text>{t("case.profile_withheld", fieldValues(t, shown.withheld))}</Text>
            )}
            {changed !== null && (
              <>
                <Notice text={t("case.profile_changed")} />
                <Text variant="title" level={3}>
                  {t("case.profile_now")}
                </Text>
                <Words words={changed} />
              </>
            )}
          </>
        )}
        {shown !== null && shown.kind !== "profile" && (
          <Notice
            text={t(...profileSentence(shown))}
            {...(shown.kind === "failed" && {
              action: { label: t("moderation.retry"), onPress: profile.retry },
            })}
          />
        )}
      </Panel>
    </>
  );
}

/** A profile's words, each under its label. A profile without a bio says so, so nobody looks for one. */
function Words({ words }: { words: ProfileWords }) {
  const t = useText();
  return (
    <>
      <Quoted label={t("case.profile_handle")} text={words.handle} />
      <Quoted label={t("case.profile_name")} text={words.display_name} />
      {words.bio == null ? (
        <Text>{t("case.profile_no_bio")}</Text>
      ) : (
        <Quoted label={t("case.profile_bio")} text={words.bio} />
      )}
      {words.goal != null && <Quoted label={t("case.profile_goal")} text={words.goal} />}
      {words.links != null && <Quoted label={t("case.profile_links")} text={words.links} />}
      {words.title != null && <Quoted label={t("case.profile_title")} text={words.title} />}
      {words.legal_notice != null && (
        <Quoted label={t("case.profile_legal_notice")} text={words.legal_notice} />
      )}
    </>
  );
}

/**
 * The reported messages as the hub's staff read gave them, by number: when
 * each was sent, its text, its photo behind a press and what it answers; then what the hub proved of
 * them and what it cannot know. It names no conversation and nobody but who
 * wrote them. Or why it shows none.
 */
export function ReportedMessages({
  view,
  messages: { shown, retry },
  frames,
}: {
  view: CaseView;
  messages: CaseRead<MessagesShown>;
  frames: ImageFrames;
}) {
  const t = useText();
  return (
    <>
      <Text variant="title" level={2}>
        {t("case.messages")}
      </Text>
      <Panel>
        <Text>{t("case.writer", { author: accountOf(view) })}</Text>
        {shown === null && <Text>{t("loading")}</Text>}
        {shown?.kind === "messages" && (
          <>
            {shown.messages.map(({ message_id, received_at, text, photo }, place) => {
              const answers = answersOf(shown.messages, place);
              const label = t("case.message", { number: place + 1, at: received_at * 1000 });
              return (
                <View key={message_id}>
                  <Quoted label={label} text={text} />
                  {photo != null && (
                    <PhotoOfMessage
                      id={message_id}
                      mediaType={photo}
                      number={place + 1}
                      frames={frames}
                    />
                  )}
                  {answers !== null && <Text variant="caption">{t(...answers)}</Text>}
                </View>
              );
            })}
            <Text>{t("case.messages_proven")}</Text>
            <Text>{t("case.messages_unproven")}</Text>
          </>
        )}
        {shown?.kind === "gone" && <Notice text={t("case.messages_absent")} />}
        {shown?.kind === "failed" && (
          <Notice
            text={t(shown.refusal)}
            action={{ label: t("moderation.retry"), onPress: retry }}
          />
        )}
      </Panel>
    </>
  );
}

/**
 * The page of the reported organisation or project as the hub's staff read gave it: the
 * words the case is about, who sees the page, and what it says now when that
 * differs; or why it shows none.
 */
export function ReportedPage({
  kind,
  view,
  page: { shown, outdated, retry },
  frames,
}: {
  kind: PageKind;
  view: CaseView;
  page: CaseRead<PageShown>;
  frames: ImageFrames;
}) {
  const t = useText();
  return (
    <>
      <Text variant="title" level={2}>
        {t(`case.${kind}`)}
      </Text>
      <Panel>
        <Text>
          {kind === "project"
            ? t("case.project_id", { project: view.content.project_id ?? "" })
            : t("case.organisation_id", { organisation: view.content.organisation_id ?? "" })}
        </Text>
        {shown === null && <Text>{t("loading")}</Text>}
        {shown?.kind === "page" && (
          <>
            <PageText kind={kind} words={shown.reported} />
            <PagePictures pictures={shown.pictures} outdated={outdated} frames={frames} />
            {!outdated && <Text>{t(`case.${kind}_state`, { state: shown.state })}</Text>}
            {shown.changed !== null && (
              <>
                <Notice text={t("case.organisation_changed")} />
                <Text variant="title" level={3}>
                  {t("case.organisation_now")}
                </Text>
                <PageText kind={kind} words={shown.changed} />
              </>
            )}
          </>
        )}
        {shown?.kind === "failed" && (
          <Notice
            text={t(shown.refusal)}
            action={{ label: t("moderation.retry"), onPress: retry }}
          />
        )}
      </Panel>
    </>
  );
}

/**
 * What one side wrote in a request to work together, as the hub's staff read
 * gave it: its words at the report, whether the request stands and whether
 * newer terms exist; or why it shows none.
 */
export function ReportedRequest({
  view,
  request: { shown, outdated, retry },
}: {
  view: CaseView;
  request: CaseRead<RequestShown>;
}) {
  const t = useText();
  return (
    <>
      <Text variant="title" level={2}>
        {t("case.request")}
      </Text>
      <Panel>
        <Text>{t("case.account", { account: authorOf(view.content) })}</Text>
        {shown === null && <Text>{t("loading")}</Text>}
        {shown?.kind === "request" && (
          <>
            {requestRows(shown.reported).map(([label, values, text]) => (
              <Quoted key={`${label} ${values.place}`} label={t(label, values)} text={text} />
            ))}
            {!outdated && <Text>{t("case.request_state", { state: shown.state })}</Text>}
            {shown.newer && <Notice text={t("case.request_newer")} />}
          </>
        )}
        {shown?.kind === "gone" && <Notice text={t("case.request_absent")} />}
        {shown?.kind === "failed" && (
          <Notice
            text={t(shown.refusal)}
            action={{ label: t("moderation.retry"), onPress: retry }}
          />
        )}
      </Panel>
    </>
  );
}

/** What opens the pictures of the page the case `view` names, as the hub's staff read gives them. */
export function pictureOpener(staff: StaffClient, view: CaseView): Open {
  return ({ original }, signal) => {
    const known = view.known_images?.some(({ content_id }) => content_id === original) === true;
    const read = (stop: AbortSignal) => staff.caseImage(view.case_id, original, stop, known);
    return openPicture(read, webDecoder, known, signal);
  };
}

/** A picture as `PostImages` takes one, at the place `block`: square, aspect ratio code 1, which the hub checked. */
function pageImage(block: number, original: string): VerifiedImage {
  return {
    ...{ block, original, size: 0, mediaType: "image/jpeg", locations: [] },
    ...{ altText: null, aspectRatio: 1, hub: null },
  };
}

/** The picture of the reported page, as it was at the report, and the one it has now if that is another. */
function PagePictures({
  pictures: { reported, now, removed },
  outdated,
  frames,
}: {
  pictures: Pictures;
  outdated: boolean;
  frames: ImageFrames;
}) {
  const t = useText();
  return (
    <>
      <Text variant="caption" tone="muted">
        {t(reported == null ? "case.picture_none" : "case.picture_reported")}
      </Text>
      {reported != null && (
        <PostImages images={[pageImage(0, reported)]} frames={frames} described={false} />
      )}
      {!outdated && removed && <Text>{t("case.picture_removed")}</Text>}
      {!outdated && now !== reported && (
        <Notice text={t(now == null ? "case.picture_gone" : "case.picture_changed")} />
      )}
      {!outdated && now != null && now !== reported && (
        <PostImages images={[pageImage(1, now)]} frames={frames} described={false} />
      )}
    </>
  );
}

/** The words of a page, each under its label. */
function PageText({ kind, words }: { kind: PageKind; words: PageWords }) {
  const t = useText();
  return pageRows(kind, words).map(([label, text]) =>
    text === null ? (
      <Text key={label}>{t(label)}</Text>
    ) : (
      <Quoted key={label} label={t(label)} text={text} />
    ),
  );
}
