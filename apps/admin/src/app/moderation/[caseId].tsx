// One case: its reports, its decision, the post or the comment it names,
// and the complaints against the decision. Every string
// of the hub's answers is other people's words and, for an illegal report,
// a name and an email address: this screen shows them as plain text and
// keeps them in its own state only, which goes with the screen.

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
import { Notice, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { router, useLocalSearchParams } from "expo-router";
import { type ComponentRef, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../../device/DeviceProvider";
import type { Hub } from "../../device/hub";
import { useText } from "../../i18n";
import { ComplaintForm } from "../../moderation/ComplaintForm";
import {
  type ComplaintDecision,
  type ComplaintView,
  outcomesFor,
  reversalOf,
} from "../../moderation/complaint";
import { DecisionForm } from "../../moderation/DecisionForm";
import { caseOutcomesFor } from "../../moderation/decision";
import { delistedOf, openImage } from "../../moderation/images";
import {
  type ImageFrames,
  type Open,
  PostImages,
  useImageFrames,
} from "../../moderation/PostImages";
import { useQueue } from "../../moderation/queue";
import {
  appealCommentNotice,
  appealCommentNoticeValues,
  type CaseView,
  type CommentShown,
  commentSentence,
  commentShown,
  type Decision,
  decisionNotes,
  type Kind,
  kindOf,
  plain,
  postNotice,
  postParts,
  reversedOf,
  when,
  wordFor,
} from "../../moderation/words";
import { Heading } from "../../screens/Heading";
import { type Refusal, readsMeAgain, refusalOf } from "../../staff/refusal";

/** The screen of one case. Each case id gets a screen of its own, so nothing of one case shows under another's address. */
export default function Case() {
  const { caseId = "" } = useLocalSearchParams<{ caseId: string }>();
  return <CaseScreen key={caseId} caseId={caseId} />;
}

function CaseScreen({ caseId }: { caseId: string }) {
  const t = useText();
  const { step, announce, readMe } = useDevice();
  const { leave, drop } = useQueue();
  const [read, setRead] = useState<CaseView | Refusal | null>(null);
  const [attempt, setAttempt] = useState(0);
  // Set once this screen's decision stands, or another moderator's stood first.
  const [decided, setDecided] = useState<"here" | "first" | null>(null);
  // The complaint decided last on this screen, and whether someone decided it first.
  const [complaintDone, setComplaintDone] = useState<{ id: string; first: boolean } | null>(null);
  const client = step.kind === "signed_in" ? step.client : null;
  useEffect(() => leave(caseId), [leave, caseId]);
  const isClosed = read !== null && typeof read !== "string" && closed(read);
  useEffect(() => {
    if (isClosed) drop(caseId);
  }, [isClosed, drop, caseId]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    if (client === null) return;
    const abort = new AbortController();
    setRead(null);
    void client.readCase(caseId, abort.signal).then((answer) => {
      if (abort.signal.aborted) return;
      const next = answer.ok ? answer.data : refusalOf(answer.error);
      setRead(next);
      if (typeof next === "string" && readsMeAgain(next)) void readMe();
    });
    return () => abort.abort();
  }, [client, caseId, attempt, readMe]);
  if (step.kind !== "signed_in") return null;
  // A second logged read that keeps the screen and its forms, for a refusal
  // that may not fit the read; `null` when it fails, which keeps the first.
  const readAgain = async (signal: AbortSignal): Promise<CaseView | null> => {
    const answer = await step.client.readCase(caseId, signal);
    if (!answer.ok || signal.aborted) return null;
    setRead(answer.data);
    return answer.data;
  };
  const back = (
    <View style={{ alignItems: "flex-start" }}>
      <PillButton
        role="link"
        href="/moderation"
        onPress={() => router.navigate("/moderation")}
        label={t("case.back")}
      />
    </View>
  );
  return (
    <>
      <Heading>{t("case.title")}</Heading>
      {back}
      {read === null && <Text>{t("loading")}</Text>}
      {typeof read === "string" && (
        <Notice
          text={t(read)}
          action={{ label: t("moderation.retry"), onPress: () => setAttempt(attempt + 1) }}
        />
      )}
      {decided === "first" && <Notice text={t("decide.closed_first")} />}
      {read !== null && typeof read !== "string" && (
        <CaseBody
          view={read}
          hub={step.hub}
          client={step.client}
          form={
            closed(read)
              ? null
              : (kind, post, seen, comment) => (
                  <DecisionForm
                    client={step.client}
                    caseId={caseId}
                    kind={kind}
                    startedBy={read.started_by}
                    post={post}
                    seen={seen}
                    comment={comment}
                    onDecided={(decision) => {
                      // The hub's answer is the decision the case now holds:
                      // no second read, which the staff log would record.
                      setRead({ ...read, state: "closed", decision });
                      setDecided("here");
                      announce("decide.done");
                    }}
                    onClosedFirst={() => {
                      setDecided("first");
                      setAttempt((n) => n + 1);
                    }}
                  />
                )
          }
          focusDecision={decided !== null}
          complaints={(kind, post, seen) =>
            read.complaints.map((complaint) => {
              const id = complaint.complaint_id;
              const done = complaintDone?.id === id ? complaintDone : null;
              const reversal = reversalOf(read, complaint.party);
              const decide = (decision: ComplaintDecision) => {
                // The hub's answer is the complaint's decision: no second read.
                // From the state as it then is: the answer of another complaint
                // of this case may have landed since the press.
                setRead((now) =>
                  now === null || typeof now === "string"
                    ? now
                    : {
                        ...now,
                        complaints: now.complaints.map((c) =>
                          c.complaint_id === id ? { ...c, decision } : c,
                        ),
                      },
                );
                setComplaintDone({ id, first: false });
                announce("complaint.done");
              };
              return (
                <ComplaintPanel
                  key={id}
                  kind={kind}
                  complaint={complaint}
                  focus={done !== null}
                  first={done?.first === true}
                  form={
                    kind === null ||
                    read.decision == null ||
                    complaint.decision != null ||
                    outcomesFor(reversal).length === 0
                      ? null
                      : (who) => (
                          <ComplaintForm
                            client={step.client}
                            complaint={complaint}
                            kind={kind}
                            reversal={reversal}
                            post={post}
                            seen={seen}
                            who={who}
                            firstModerator={read.decision?.staff === step.me.staff}
                            onDecided={decide}
                            onFirst={() => {
                              setComplaintDone({ id, first: true });
                              setAttempt((n) => n + 1);
                            }}
                            readAgain={readAgain}
                          />
                        )
                  }
                />
              );
            })
          }
        />
      )}
    </>
  );
}

/**
 * The reports, a closed case's decision, what the case names, its
 * complaints and, for an open case of a kind this version can show, the
 * form. A comment shows before the post it stands under, which is its
 * context; a kind this version does not know shows nothing in its place,
 * never a post, and no form.
 */
function CaseBody({
  view,
  hub,
  client,
  form,
  focusDecision,
  complaints,
}: {
  view: CaseView;
  hub: Hub;
  client: StaffClient;
  /**
   * The form for an open case, given what the case names, the read of the
   * post it decides on, if it names one, how many of its images showed,
   * and what shows of the comment, if it names one.
   */
  form:
    | ((kind: Kind, post: PostRead | null, seen: number, comment: CommentShown | null) => ReactNode)
    | null;
  focusDecision: boolean;
  /** The complaints, given what the case names, the read of the post and how many of its images showed. */
  complaints: (kind: Kind | null, post: PostRead | null, seen: number) => readonly ReactNode[];
}) {
  const t = useText();
  const intl = useIntl();
  const reversed = reversedOf(view);
  const startedBy: string = view.started_by;
  // A case this version knows no decision for shows nothing of its content
  // and reads none of it: it is treated as a kind this version does not know.
  const named = kindOf(view.content);
  const kind = named !== null && caseOutcomesFor(startedBy, named).length > 0 ? named : null;
  const isAppeal = startedBy === "appeal";
  const { post_id: postId, author } = view.content;
  const { read: post, open } = usePost(
    hub,
    kind === null ? null : postId,
    kind === "post" ? author : null,
    reversed,
  );
  const decision = view.decision ?? null;
  const delisted = useMemo(() => delistedOf(post, decision), [post, decision]);
  const frames = useImageFrames(open, delisted);
  const comment = useComment(client, hub, kind === "comment" ? view : null, reversed);
  // The form decides on the post only in a case of a post.
  const decided = kind === "post" ? post : null;
  return (
    <>
      {isAppeal && kind === "comment" && <Text>{t("case.about_appeal", { author })}</Text>}
      {!isAppeal && kind === "comment" && <Text>{t("case.about_comment", { author })}</Text>}
      {kind === null && <Notice text={t("case.about_unknown")} />}
      <Text>
        {t(closed(view) ? "case.closed" : "case.open", { opened: when(intl, view.opened_at) })}
      </Text>
      {view.reports.length > 0 && (
        <Text variant="title" level={2}>
          {t("case.reports")}
        </Text>
      )}
      {view.reports.map((report) => (
        <Panel key={report.report_id}>
          <Text>
            {t("case.report", {
              received: when(intl, report.received_at),
              category: word(t, "category", report.category),
              ground: word(t, "ground", report.ground),
            })}
          </Text>
          <Quoted label={t("case.explanation")} text={report.explanation} />
          {report.contact != null && (
            <>
              <Quoted label={t("case.name")} text={report.contact.name} />
              <Quoted label={t("case.email")} text={report.contact.email} />
            </>
          )}
        </Panel>
      ))}
      {view.decision != null && (
        <DecisionPanel
          decision={view.decision}
          kind={kind}
          reversed={reversed}
          focus={focusDecision}
        />
      )}
      {kind === "post" && (
        <ReportedPost view={view} post={post} frames={frames} heading="case.post" author={author} />
      )}
      {kind === "comment" && (
        <>
          <ReportedComment view={view} comment={comment} appeal={isAppeal} />
          <ReportedPost
            view={view}
            post={post}
            frames={frames}
            heading="case.comment_post"
            author={post?.kind === "verified" ? post.post.accountText : null}
          />
        </>
      )}
      {view.complaints.length > 0 && (
        <Text variant="title" level={2}>
          {t("case.complaints")}
        </Text>
      )}
      {complaints(kind, decided, frames.seen)}
      {kind !== null && form?.(kind, decided, frames.seen, comment.shown)}
    </>
  );
}

/** Whether the case is closed. The state is read as a string, see `wordFor`. */
function closed(view: CaseView): boolean {
  const state: string = view.state;
  return state === "closed";
}

/** A closed-set value in words, or the value itself, shown as text, for one this version does not know. */
function word(
  t: ReturnType<typeof useText>,
  prefix: "category" | "ground" | "outcome" | "reason",
  value: string,
): string {
  const id = wordFor(prefix, value);
  return id === null ? plain(value) : t(id);
}

/**
 * Text from the hub under a label of the app's own, so it cannot pose as
 * the app's words. React renders it as a text node, never as markup or a
 * link; `plain` shows its hidden characters; react-native-web sets the
 * element's direction to `auto`, which isolates it from the text around
 * it, and wraps a word longer than the line.
 */
function Quoted({ label, text }: { label: string; text: string }) {
  return (
    <View>
      <Text variant="caption" tone="muted">
        {label}
      </Text>
      <Text>{plain(text)}</Text>
    </View>
  );
}

/**
 * A closed case's decision on content of `kind`, which `reversed` says a
 * complaint reversed. `focus` puts focus on its heading, once the decision
 * made here stands. For a kind this version does not know, it says
 * nothing of what the decision did.
 */
function DecisionPanel({
  decision,
  kind,
  reversed,
  focus,
}: {
  decision: Decision;
  kind: Kind | null;
  reversed: boolean;
  focus: boolean;
}) {
  const t = useText();
  const intl = useIntl();
  const heading = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    if (focus) webElement(heading.current)?.focus();
  }, [focus]);
  return (
    <>
      <View ref={heading} tabIndex={-1}>
        <Text variant="title" level={2}>
          {t("case.decision")}
        </Text>
      </View>
      <Panel>
        <Text>{t("case.outcome", { outcome: word(t, "outcome", decision.outcome) })}</Text>
        {decision.ground != null && (
          <Text>{t("case.decision_ground", { ground: word(t, "ground", decision.ground) })}</Text>
        )}
        {decision.law != null && <Quoted label={t("case.law")} text={decision.law} />}
        {decision.rule != null && (
          <Text>{t("case.rule", { rule: word(t, "category", decision.rule) })}</Text>
        )}
        {(kind === null ? [] : decisionNotes(decision, reversed, kind)).map(([id, values]) => (
          <Text key={id}>{t(id, values)}</Text>
        ))}
        <Quoted label={t("case.explanation")} text={decision.explanation} />
        <Text>
          {t("case.decided", { decided: when(intl, decision.decided_at), staff: decision.staff })}
        </Text>
      </Panel>
    </>
  );
}

/**
 * One complaint: who lodged it, when, and their text; then its decision,
 * or the form that decides it. `focus` puts focus on its heading once it
 * is decided here, and `first` says someone decided it first.
 */
function ComplaintPanel({
  kind,
  complaint,
  focus,
  first,
  form,
}: {
  /** What the case names, `null` for a kind this version does not know. */
  kind: Kind | null;
  complaint: ComplaintView;
  focus: boolean;
  first: boolean;
  /** The form for an open complaint, given which complaint it is in words. */
  form: ((who: string) => ReactNode) | null;
}) {
  const t = useText();
  const intl = useIntl();
  const heading = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    if (focus) webElement(heading.current)?.focus();
  }, [focus]);
  const { party, decision } = complaint;
  const received = when(intl, complaint.received_at);
  const words = { party, received, kind: kind ?? "other" };
  return (
    <Panel>
      <View ref={heading} tabIndex={-1}>
        <Text variant="title" level={3}>
          {t("complaint.from", words)}
        </Text>
      </View>
      <Quoted label={t("complaint.text")} text={complaint.explanation} />
      {first && <Notice text={t("complaint.decided_first")} />}
      {decision != null && (
        <>
          <Text>{t("complaint.outcome", { outcome: plain(decision.outcome) })}</Text>
          <Quoted label={t("complaint.reasons")} text={decision.reasons} />
          {decision.same_moderator && <Text>{t("complaint.same_moderator")}</Text>}
          {decision.removal_case_id != null && (
            <RemovalCase caseId={decision.removal_case_id} kind={kind ?? "other"} />
          )}
          <Text>
            {t("case.decided", { decided: when(intl, decision.decided_at), staff: decision.staff })}
          </Text>
        </>
      )}
      {decision == null && form?.(t("complaint.who", words))}
    </Panel>
  );
}

/** That a reversal removed the content on a case of its own, and the link that opens it. */
function RemovalCase({ caseId, kind }: { caseId: string; kind: Kind | "other" }) {
  const t = useText();
  return (
    <>
      <Text>{t("complaint.removal", { kind })}</Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          role="link"
          href={`/moderation/${caseId}`}
          onPress={() => router.navigate({ pathname: "/moderation/[caseId]", params: { caseId } })}
          label={t("complaint.removal_case")}
        />
      </View>
    </>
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
function usePost(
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

function ReportedPost({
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
  /** The author's account, or `null` while the post has not verified. */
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
function useComment(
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
    if (caseId === null || postId === null || commentId == null || writer === null) return;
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
function ReportedComment({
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
  const { author } = view.content;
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
        <Text>{t("case.writer", { author })}</Text>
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
        {cannotPublish !== null && (
          <Notice text={t(cannotPublish, appealCommentNoticeValues(shown))} />
        )}
      </Panel>
    </>
  );
}
