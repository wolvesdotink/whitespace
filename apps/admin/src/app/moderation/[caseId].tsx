// One case: its reports, its decision, the post, comment, story, profile,
// page, request or messages it names, and the complaints against the decision. Every
// string of the hub's answers is other people's words and, for an illegal
// report, a name and an email address: this screen shows them as plain text
// and keeps them in its own state only, which goes with the screen.

import type { ApiError } from "@whitespace/api-client";
import { type StaffClient, systemClock } from "@whitespace/crypto";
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
  liftsUnfounded,
  outcomesFor,
  reversalOf,
  sanctionOf,
} from "../../moderation/complaint";
import {
  pictureOpener,
  Quoted,
  ReportedComment,
  ReportedMessages,
  ReportedPage,
  ReportedPost,
  ReportedProfile,
  ReportedRequest,
  ReportedStory,
  useComment,
  useMessages,
  usePage,
  usePost,
  usePostUnder,
  useProfile,
  useRequest,
  useStory,
} from "../../moderation/content";
import { type CrimeReportView, withNote } from "../../moderation/crime";
import { Danger } from "../../moderation/Danger";
import { DecisionForm } from "../../moderation/DecisionForm";
import { caseOutcomesFor } from "../../moderation/decision";
import { delistedOf } from "../../moderation/images";
import { KnownImages, NoticeForm } from "../../moderation/known";
import { CaseOrders } from "../../moderation/orders";
import { useImageFrames } from "../../moderation/PostImages";
import { useQueue } from "../../moderation/queue";
import { SuspensionEndForm } from "../../moderation/SuspensionEndForm";
import { TakeBackForm } from "../../moderation/TakeBackForm";
import { type Member, takesBack } from "../../moderation/takeBack";
import {
  accountOf,
  areaName,
  authorOf,
  type CaseView,
  closed,
  type Decision,
  decisionNotes,
  heldOr,
  type Kind,
  kindOf,
  otherReader,
  plain,
  reversedOf,
  type Shown,
  suspensionRuns,
  when,
  word,
} from "../../moderation/words";
import { CopyButton } from "../../screens/CopyButton";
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
  const [read, setRead] = useState<CaseView | Refusal | "case.not_found" | null>(null);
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
      const next = answer.ok ? answer.data : unreadOf(answer.error);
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
  // After an answer that changed what the case says of its reports, which the
  // answer does not hold: one more logged read, which keeps the screen. When
  // it fails, the page says so and offers to try again.
  const readReports = async () => {
    const again = await readAgain(new AbortController().signal);
    if (again === null) setAttempt((n) => n + 1);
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
          {...(read !== "case.not_found" && {
            action: { label: t("moderation.retry"), onPress: () => setAttempt(attempt + 1) },
          })}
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
              : (content) => (
                  <DecisionForm
                    client={step.client}
                    caseId={caseId}
                    content={content}
                    startedBy={read.started_by}
                    known={read.known_images?.map(({ content_id }) => content_id) ?? []}
                    reports={read.reports}
                    orders={read.orders.filter(({ ended }) => ended == null)}
                    me={step.me.staff}
                    record={read.author_record ?? null}
                    ownerRemovals={read.owner_removals ?? 0}
                    onDecided={(decision, unfounded) => {
                      // The hub's answer is the decision the case now holds:
                      // no second read, which the staff log would record,
                      // unless it called reports unfounded.
                      setRead({ ...read, state: "closed", decision });
                      setDecided("here");
                      announce("decide.done");
                      if (unfounded) void readReports();
                    }}
                    onClosedFirst={() => {
                      setDecided("first");
                      setAttempt((n) => n + 1);
                    }}
                  />
                )
          }
          me={{ staff: step.me.staff, owner: step.me.permissions.includes("manage_staff") }}
          onChanged={(decision, done) => {
            setRead((now) => (typeof now === "object" && now ? { ...now, decision } : now));
            setDecided("here");
            announce(done);
          }}
          onNoted={(note) =>
            setRead((now) =>
              typeof now === "object" && now
                ? { ...now, crime_reports: withNote(now.crime_reports ?? [], note) }
                : now,
            )
          }
          focusDecision={decided !== null}
          complaints={(content) =>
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
                if (liftsUnfounded(read, complaint.party, decision.outcome)) void readReports();
              };
              return (
                <ComplaintPanel
                  key={id}
                  kind={content?.kind ?? null}
                  complaint={complaint}
                  focus={done !== null}
                  first={done?.first === true}
                  leftTo={read.complaints_left_to ?? []}
                  form={
                    content === null ||
                    read.decision == null ||
                    complaint.decision != null ||
                    outcomesFor(reversal, content).length === 0
                      ? null
                      : (who) => (
                          <ComplaintForm
                            client={step.client}
                            complaint={complaint}
                            content={content}
                            reversal={reversal}
                            who={who}
                            firstModerator={read.decision?.staff === step.me.staff}
                            sanction={sanctionOf(read.decision ?? null)}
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

/** Why a case does not show: no case has its id, or the refusal of any staff request. */
function unreadOf(error: ApiError): Refusal | "case.not_found" {
  const missing = error.kind === "problem" && error.is("case_not_found");
  return missing ? "case.not_found" : refusalOf(error);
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
  me,
  onChanged,
  onNoted,
  focusDecision,
  complaints,
}: {
  view: CaseView;
  hub: Hub;
  client: StaffClient;
  /** The form for an open case, given what the case names and what shows of it. */
  form: ((content: Shown) => ReactNode) | null;
  /** An owner can let the author read a removal before its time, and take back every decision. */
  me: Member;
  /** The decision holds something else now, and what to announce. */
  onChanged: (
    decision: Decision,
    done: "suspension.done" | "notice.done" | "take_back.done",
  ) => void;
  /** What a moderator told the police now. */
  onNoted: (note: CrimeReportView) => void;
  focusDecision: boolean;
  /** The complaints, given what the case names, `null` for a kind this version does not know. */
  complaints: (content: Shown | null) => readonly ReactNode[];
}) {
  const t = useText();
  const theme = useTheme();
  const intl = useIntl();
  const reversed = reversedOf(view);
  const other = otherReader(view);
  const startedBy: string = view.started_by;
  // A case this version knows no decision for shows nothing of its content
  // and reads none of it: it is treated as a kind this version does not know.
  const named = kindOf(view.content);
  const kind = named !== null && caseOutcomesFor(startedBy, named).length > 0 ? named : null;
  const isAppeal = startedBy === "appeal";
  const postId = view.content.post_id ?? null;
  const author = authorOf(view.content);
  const post = usePost(client, hub, kind === "post" ? view : null, reversed);
  const under = usePostUnder(client, hub, kind === "comment" ? postId : null);
  const decision = view.decision ?? null;
  const comment = useComment(client, hub, kind === "comment" ? view : null, reversed);
  const story = useStory(client, hub, kind === "story" ? view : null, reversed);
  const profile = useProfile(client, hub, kind === "profile" ? view : null, reversed);
  const paged = kind === "organisation" || kind === "project" ? kind : null;
  const page = usePage(client, hub, paged !== null ? view : null, reversed);
  const request = useRequest(client, hub, kind === "request" ? view : null, reversed);
  const messages = useMessages(client, hub, kind === "messages" ? view : null);
  // A case shows the images of a post, of a story or of messages, never of two of them.
  const read = kind === "comment" ? under.shown : (post.shown?.read ?? null);
  const pictured = kind === "story" ? story.shown : kind === "messages" ? messages.shown : read;
  const delisted = useMemo(() => delistedOf(pictured, decision), [pictured, decision]);
  const source =
    kind === "story" ? story : kind === "comment" ? under : kind === "messages" ? messages : post;
  const frames = useImageFrames(
    kind === "profile" || paged !== null ? pictureOpener(client, view) : source.open,
    delisted,
  );
  const { seen } = frames;
  // The places of the videos and recordings that played in this visit of the case.
  const [played, setPlayed] = useState<ReadonlySet<number>>(() => new Set());
  const playing = {
    delisted,
    onPlays: (place: number) => setPlayed((now) => new Set(now).add(place)),
  };
  const shown = ((): Shown | null => {
    switch (kind) {
      case null:
        return null;
      case "post":
        return {
          ...{ kind, read, topic: post.shown?.topic, area: post.shown?.area },
          ...{ markedAsAd: post.shown?.markedAsAd, seen, played: played.size },
        };
      case "comment":
        return { kind, shown: comment.shown };
      case "story":
        return { kind, shown: story.shown, seen, played: played.size };
      case "profile":
        return { kind, shown: profile.shown };
      case "organisation":
      case "project":
        return { kind, shown: page.shown };
      case "request":
        return { kind, shown: request.shown };
      case "messages":
        return { kind, shown: messages.shown, seen };
    }
  })();
  return (
    <>
      <View style={{ gap: theme.space.sm }}>
        <View>
          <Text variant="caption" tone="muted">
            {t("moderation.reference")}
          </Text>
          <Text selectable testID="reference">
            {view.case_id}
          </Text>
        </View>
        <CopyButton
          text={view.case_id}
          action="case.copy"
          copied="case.copied"
          failed="case.copy_failed"
        />
      </View>
      {isAppeal && kind === "comment" && <Text>{t("case.about_appeal", { author })}</Text>}
      {!isAppeal && kind === "comment" && <Text>{t("case.about_comment", { author })}</Text>}
      {kind === null && <Notice text={t("case.about_unknown")} />}
      {view.author_organisation != null && (
        <Text>{t("case.by_organisation", { name: plain(view.author_organisation) })}</Text>
      )}
      <Text>
        {t(closed(view) ? "case.closed" : "case.open", { opened: when(intl, view.opened_at) })}
      </Text>
      {other !== null && (
        <Notice
          text={t("case.read_by_other", { staff: other.staff, read: when(intl, other.read_at) })}
        />
      )}
      <CaseOrders orders={view.orders} open={!closed(view)} />
      <KnownImages view={view} />
      <Danger client={client} view={view} onNoted={onNoted} />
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
          {report.without_account && <Text>{t("case.without_account")}</Text>}
          <Quoted label={t("case.explanation")} text={report.explanation} />
          {report.contact != null && (
            <>
              <Quoted label={t("case.name")} text={report.contact.name} />
              <Quoted label={t("case.email")} text={report.contact.email} />
            </>
          )}
          {report.unfounded != null && (
            <Text>
              {report.unfounded.lifted_at == null
                ? t("case.unfounded", {
                    measure: report.unfounded.measure,
                    until: (report.unfounded.until ?? 0) * 1000,
                  })
                : t("case.unfounded_lifted", { lifted: report.unfounded.lifted_at * 1000 })}
            </Text>
          )}
        </Panel>
      ))}
      {view.decision != null && (
        <DecisionPanel
          // What ends it, or a part of it, and the notice take focus anew.
          key={`${view.decision.suspension_end?.ended_at} ${view.decision.untold_until} ${view.decision.taken_back?.taken_back_at}`}
          decision={view.decision}
          kind={kind}
          reversed={reversed}
          focus={focusDecision}
        />
      )}
      {suspensionRuns(view, systemClock()) && (
        <SuspensionEndForm
          client={client}
          caseId={view.case_id}
          kind={kind}
          onEnded={(decision) => onChanged(decision, "suspension.done")}
        />
      )}
      {me.owner && decision?.untold_until != null && !decision.silent && (
        <NoticeForm
          client={client}
          caseId={view.case_id}
          takenBack={decision.taken_back != null}
          onTold={() => {
            const { untold_until: _, ...told } = decision;
            onChanged(told, "notice.done");
          }}
        />
      )}
      {kind !== null && takesBack(view, me) && (
        <TakeBackForm
          client={client}
          view={view}
          kind={kind}
          onTakenBack={(decision) => onChanged(decision, "take_back.done")}
        />
      )}
      {kind === "post" && (
        <ReportedPost
          post={read}
          state={heldOr(view, post.shown?.state ?? null)}
          topic={post.shown?.topic}
          area={post.shown?.area && areaName(post.shown.area, intl.locale)}
          markedAsAd={post.shown?.markedAsAd}
          paidBy={post.shown?.paidBy}
          outdated={post.outdated}
          frames={frames}
          playing={{
            content: { recordings: post.shown?.recordings ?? new Map(), ...post },
            ...playing,
          }}
          heading="case.post"
          author={accountOf(view)}
          retry={post.retry}
        />
      )}
      {kind === "comment" && (
        <>
          <ReportedComment view={view} comment={comment} appeal={isAppeal} />
          <ReportedPost
            post={read}
            state={null}
            frames={frames}
            heading="case.comment_post"
            author={read?.kind === "verified" ? read.post.accountText : null}
          />
        </>
      )}
      {kind === "story" && (
        <ReportedStory
          view={view}
          story={story}
          frames={frames}
          playing={{
            content: {
              recordings: story.shown?.kind === "story" ? story.shown.recordings : new Map(),
              ...story,
            },
            ...playing,
          }}
        />
      )}
      {kind === "profile" && <ReportedProfile view={view} profile={profile} frames={frames} />}
      {paged !== null && <ReportedPage kind={paged} view={view} page={page} frames={frames} />}
      {kind === "request" && <ReportedRequest view={view} request={request} />}
      {kind === "messages" && <ReportedMessages view={view} messages={messages} frames={frames} />}
      {view.complaints.length > 0 && (
        <Text variant="title" level={2}>
          {t("case.complaints")}
        </Text>
      )}
      {complaints(shown)}
      {shown !== null && form?.(shown)}
    </>
  );
}

/**
 * A closed case's decision on content of `kind`, which `reversed` says no
 * longer holds. `focus` puts focus on its heading, once the decision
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
  const notes = kind === null ? [] : decisionNotes(t, decision, reversed, kind, intl.locale);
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
        {notes.map(([id, values]) => (
          <Text key={id}>{t(id, values)}</Text>
        ))}
        {decision.suspension_end != null && (
          <Quoted label={t("suspension.reasons")} text={decision.suspension_end.reasons} />
        )}
        {decision.taken_back != null && (
          <>
            <Text>
              {t("case.taken_back", {
                at: when(intl, decision.taken_back.taken_back_at),
                staff: decision.taken_back_by ?? "",
              })}
            </Text>
            <Quoted label={t("take_back.reasons")} text={decision.taken_back.reasons} />
          </>
        )}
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
  leftTo,
  form,
}: {
  /** What the case names, `null` for a kind this version does not know. */
  kind: Kind | null;
  complaint: ComplaintView;
  focus: boolean;
  first: boolean;
  /** The staff ids of who decides the open complaint in place of the signed-in member, who made the case's decision; empty when that member can. */
  leftTo: readonly string[];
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
      {complaint.without_account && <Text>{t("case.without_account")}</Text>}
      <Quoted label={t("complaint.text")} text={complaint.explanation} />
      {complaint.unfounded === true && <Text>{t("complaint.unfounded")}</Text>}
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
      {decision == null &&
        (leftTo.length > 0 ? (
          <Text>{t("complaint.left_to", { staff: intl.formatList(leftTo) })}</Text>
        ) : (
          form?.(t("complaint.who", words))
        ))}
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
          label={t("complaint.removal_case", { kind })}
        />
      </View>
    </>
  );
}
