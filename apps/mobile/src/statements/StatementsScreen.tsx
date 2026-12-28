import { Panel, PillButton, Text } from "@whitespace/ui";
import { useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { inWords } from "../collections/words";
import { CommentAction } from "../comments/CommentAction";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { languageName } from "../compose/rules";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { shownText } from "../messages/store";
import { useLinkTo } from "../navigation/useLinkTo";
import { advertisingOf } from "../page/advertising";
import { commentsHref } from "../people/routes";
import type { PostRecording } from "../player/read";
import type { AccountApi, Statement } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { isTopic, TOPIC_NAMES } from "../topics/topics";
import { Complaint } from "./Complaint";
import { DecisionsPage, type DecisionsWords, say, UNKNOWN_LANGUAGE } from "./DecisionsPage";
import { Disclosures } from "./Disclosures";
import { OrdersNamed } from "./OrdersNamed";
import {
  type ContentOfStatement,
  type DecisionEntry,
  type ReviewEntry,
  readStatementsPage,
  type StatementEntry,
} from "./read";
import { dateOf, inVoice, removedContent, reviewText, statementText } from "./sentences";
import { useHeld } from "./useHeld";

function languageOf(language: string | null): Record<string, unknown> {
  return language === null ? UNKNOWN_LANGUAGE : { lang: language };
}

const WORDS: DecisionsWords = {
  title: "statements.title",
  intro: "statements.intro",
  loading: "statements.loading",
  empty: "statements.empty",
  rule: null,
  more: "statements.more",
  loadingMore: "statements.loadingMore",
};

const VOICE_WORDS: DecisionsWords = {
  ...WORDS,
  title: "statements.voice.title",
  intro: "statements.voice.intro",
  empty: "statements.voice.empty",
};

/**
 * The statements of reasons about the account's content, or about what
 * `organisation` published and its page, each with the content it can show and
 * the redress.
 */
export function StatementsScreen({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation?: string;
}) {
  const [list] = useState(() =>
    organisation === undefined
      ? storesFor(api).statements
      : new PagedList<StatementEntry>((cursor) => readStatementsPage(api, cursor, organisation)),
  );
  return (
    <DecisionsPage
      list={list}
      words={organisation === undefined ? WORDS : VOICE_WORDS}
      action={
        <>
          <Waiting api={api} organisation={organisation} />
          <Disclosures api={api} organisation={organisation} list={list} />
        </>
      }
      testID="statements"
    >
      {(entry) =>
        entry.kind === "review" ? (
          <ReviewPanel key={entry.id} api={api} entry={entry} list={list} />
        ) : (
          <StatementPanel
            key={entry.id}
            api={api}
            entry={entry}
            list={list}
            organisation={organisation}
          />
        )
      }
    </DecisionsPage>
  );
}

/**
 * What nobody else sees until a person checked it. Nothing when the hub does
 * not say: the list below tells of a hub that does not answer.
 */
function Waiting({ api, organisation }: { api: AccountApi; organisation: string | undefined }) {
  const intl = useIntl();
  const held = useHeld(api, organisation);
  if (held.length === 0) return null;
  const voice = organisation === undefined ? "own" : "organisation";
  return (
    <Panel gap="md" testID="held">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "statements.held" })}
      </Text>
      {held.map(({ post_id, story_id, picture, since }) => (
        <Text key={post_id ?? story_id ?? picture}>
          {intl.formatMessage(
            { id: "statements.heldSince" },
            {
              voice,
              content: post_id != null ? "post" : story_id != null ? "story" : "picture",
              date: new Date(since * 1000),
            },
          )}
        </Text>
      ))}
      <Text>{intl.formatMessage({ id: "statements.heldMeans" })}</Text>
    </Panel>
  );
}

function StatementPanel({
  api,
  entry,
  list,
  organisation,
}: {
  api: AccountApi;
  entry: DecisionEntry;
  list: PagedList<StatementEntry>;
  organisation: string | undefined;
}) {
  const intl = useIntl();
  const own = statementText(entry.statement);
  const linkTo = useLinkTo();
  const text = organisation === undefined ? own : inVoice(own);
  const date = new Date(entry.statement.decided_at * 1000);
  const removed = removedContent(entry.statement);
  const ofComment = removed === "comment";
  const page = entry.statement.organisation ?? entry.statement.project;
  const { topic, area, outcome, content } = entry.statement;
  const post = content.post_id;
  const stays = ["topic_removed", "area_removed", "marked_as_ad"].includes(outcome);
  return (
    <Panel gap="md" testID="statement">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "statements.heading" }, { date })}
      </Text>
      {!text.complete && <Text>{intl.formatMessage({ id: "statements.incomplete" })}</Text>}
      {text.decision.map((line) => {
        const sentence = say(intl, line);
        return <Text key={sentence}>{sentence}</Text>;
      })}
      <Text tone="muted">{intl.formatMessage({ id: "statements.explanationLabel" })}</Text>
      <Text {...UNKNOWN_LANGUAGE} testID="statement-explanation">
        {text.explanation}
      </Text>
      {text.facts.map((line) => (
        <Text key={line.id}>{say(intl, line)}</Text>
      ))}
      <OrdersNamed orders={entry.statement.orders ?? []} />
      {entry.statement.profile != null && (
        <RemovedProfile
          words={entry.statement.profile}
          removed={entry.statement.withheld_fields ?? []}
        />
      )}
      {page != null &&
        (removed === "picture" ? (
          <Text>
            {intl.formatMessage({ id: "statements.pictureOf" }, { name: isolate(page.name) })}
          </Text>
        ) : (
          <RemovedPage words={page} notice={removed === "organisation"} />
        ))}
      {entry.statement.request != null && (
        <RemovedRequest words={entry.statement.request} voice={organisation !== undefined} />
      )}
      {isTopic(topic) && (
        <Text>
          {intl.formatMessage(
            { id: "topic.is" },
            { topic: intl.formatMessage({ id: TOPIC_NAMES[topic] }) },
          )}
        </Text>
      )}
      {area != null && (
        <Text>
          {intl.formatMessage({ id: "area.is" }, { place: inWords(area.name, intl.locale) })}
        </Text>
      )}
      {stays && post != null && (
        <PillButton
          label={intl.formatMessage({ id: "reports.openPost" })}
          {...linkTo(commentsHref(post))}
        />
      )}
      {entry.statement.content.kind === "messages" && (
        <MessagesAtFault messages={entry.statement.messages ?? []} />
      )}
      {entry.content.kind !== "none" && (
        <>
          <Text variant="label" level={3}>
            {intl.formatMessage({
              id: ofComment ? "statements.commentTitle" : "statements.postTitle",
            })}
          </Text>
          <RemovedContent
            content={entry.content}
            ofComment={ofComment}
            retry={() => void list.refresh()}
          />
        </>
      )}
      <Text variant="label" level={3}>
        {intl.formatMessage({ id: "statements.redressTitle" })}
      </Text>
      <Complaint
        lodge={(explanation) =>
          api.lodgeComplaint({ case_id: entry.id }, explanation, organisation)
        }
        complaint={entry.statement.complaint}
        name={intl.formatMessage({ id: NAMED_LABELS.complain.name }, { date })}
        onLodged={(complaint) => {
          list.update(entry.id, (current) =>
            current.kind === "decision"
              ? { ...current, statement: { ...current.statement, complaint } }
              : current,
          );
          storesFor(api).announcer.say("complaint.received");
        }}
        text={text.complaint}
        kept={storesFor(api).kept.text(`complaint:${entry.id}`)}
      />
      {text.redress.map((line) => (
        <Text key={line.id}>{say(intl, line)}</Text>
      ))}
      <Text variant="caption" tone="muted" selectable>
        {intl.formatMessage({ id: "statements.reference" }, { caseId: entry.id })}
      </Text>
    </Panel>
  );
}

/**
 * What the review decided of a comment, with its text while it is still
 * there, and the button that asks a person to look at it.
 */
function ReviewPanel({
  api,
  entry,
  list,
}: {
  api: AccountApi;
  entry: ReviewEntry;
  list: PagedList<StatementEntry>;
}) {
  const intl = useIntl();
  const { content, statement } = entry;
  const text = reviewText(statement);
  const date = new Date(statement.review.decided_at * 1000);
  const asked = useRef<FocusTarget>(null);
  const ask = async () => {
    const answer = await api.appealComment(entry.id);
    if (!answer.ok) return answer;
    const { case_id: complaint_id, received_at: lodged_at } = answer.value;
    list.update(entry.id, (current) =>
      current.kind === "review"
        ? {
            ...current,
            statement: {
              ...current.statement,
              complaint: { state: "lodged", complaint_id, lodged_at },
            },
          }
        : current,
    );
    storesFor(api).announcer.say("comments.appealOpen");
    focus(asked.current);
    return { ok: true } as const;
  };
  return (
    <Panel gap="md" testID="review-statement">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "statements.heading" }, { date })}
      </Text>
      {!text.complete && <Text>{intl.formatMessage({ id: "statements.incomplete" })}</Text>}
      {[...text.decision, ...text.facts].map((line) => (
        <Text key={line.id}>{say(intl, line)}</Text>
      ))}
      {content.kind !== "none" && (
        <>
          <Text variant="label" level={3}>
            {intl.formatMessage({ id: "statements.review.commentTitle" })}
          </Text>
          <RemovedContent content={content} ofComment retry={() => void list.refresh()} />
        </>
      )}
      <Text variant="label" level={3}>
        {intl.formatMessage({ id: "statements.redressTitle" })}
      </Text>
      {text.complaint !== null && (
        <View ref={asked} tabIndex={-1} testID="review-asked">
          <Text>{say(intl, text.complaint)}</Text>
        </View>
      )}
      {statement.complaint.state === "possible" && (
        <View style={{ flexDirection: "row" }}>
          <CommentAction
            testID="ask-person"
            labels={NAMED_LABELS.askPerson}
            values={{ date }}
            question="comments.appealConfirmDelete"
            run={ask}
          />
        </View>
      )}
      {text.redress.map((line) => (
        <Text key={line.id}>{say(intl, line)}</Text>
      ))}
      <Text variant="caption" tone="muted" selectable>
        {intl.formatMessage({ id: "statements.reference" }, { caseId: entry.id })}
      </Text>
    </Panel>
  );
}

/**
 * The words a decision removed, whatever the profile says by now, or all the
 * reported words when it removed none.
 */
function RemovedProfile({
  words,
  removed,
}: {
  words: NonNullable<Statement["profile"]>;
  removed: NonNullable<Statement["withheld_fields"]>;
}) {
  const intl = useIntl();
  // The words say nothing about a picture.
  if (removed.length === 1 && removed.includes("picture")) return null;
  const shows = (field: (typeof removed)[number]) =>
    removed.length === 0 || removed.includes(field);
  return (
    <>
      <Text variant="label" level={3}>
        {intl.formatMessage({ id: "statements.profileTitle" })}
      </Text>
      {shows("display_name") && <Text {...UNKNOWN_LANGUAGE}>{words.display_name}</Text>}
      {shows("handle") && <Text tone="muted" {...UNKNOWN_LANGUAGE}>{`@${words.handle}`}</Text>}
      {shows("bio") && words.bio != null && <Text {...UNKNOWN_LANGUAGE}>{words.bio}</Text>}
      {shows("goal") && words.goal != null && <Text {...UNKNOWN_LANGUAGE}>{words.goal}</Text>}
      {shows("links") && words.links != null && <Text>{words.links}</Text>}
      {shows("title") && words.title != null && <Text {...UNKNOWN_LANGUAGE}>{words.title}</Text>}
      {shows("legal_notice") && words.legal_notice != null && (
        <Text {...UNKNOWN_LANGUAGE}>{words.legal_notice}</Text>
      )}
    </>
  );
}

/** The reported words of a page, whatever it says by now, and for an organisation that its legal `notice` is left out. */
function RemovedPage({
  words,
  notice,
}: {
  words: NonNullable<Statement["organisation"]>;
  notice: boolean;
}) {
  const intl = useIntl();
  return (
    <>
      <Text variant="label" level={3}>
        {intl.formatMessage({ id: "statements.organisationTitle" })}
      </Text>
      <Text {...UNKNOWN_LANGUAGE}>{words.name}</Text>
      {words.description !== "" && <Text {...UNKNOWN_LANGUAGE}>{words.description}</Text>}
      {words.links !== undefined && <Text>{words.links.join("\n")}</Text>}
      {words.website != null && <Text>{words.website}</Text>}
      {notice && (
        <Text tone="muted">{intl.formatMessage({ id: "statements.organisationNotice" })}</Text>
      )}
    </>
  );
}

/** The reported words of the account, or of its organisation, in a request to work together, whatever stands there by now. */
function RemovedRequest({
  words,
  voice,
}: {
  words: NonNullable<Statement["request"]>;
  voice: boolean;
}) {
  const intl = useIntl();
  const { drafts = [], answers = [] } = words;
  const terms = words.terms ?? null;
  const said = (texts: readonly string[]) => {
    const text = texts.filter((one) => one !== "").join("\n");
    return text !== "" && <Text {...UNKNOWN_LANGUAGE}>{text}</Text>;
  };
  return (
    <>
      <Text variant="label" level={3}>
        {intl.formatMessage({
          id: voice ? "statements.voice.requestTitle" : "statements.requestTitle",
        })}
      </Text>
      {said([words.title, words.brief])}
      {terms !== null && (
        <>
          <Text tone="muted">
            {intl.formatMessage({ id: "statements.requestTerms" }, { number: terms.number })}
          </Text>
          {said([terms.title, terms.agreed, ...terms.parts, terms.note])}
        </>
      )}
      {drafts.length > 0 && (
        <>
          <Text tone="muted">{intl.formatMessage({ id: "statements.requestDrafts" })}</Text>
          {said(drafts)}
        </>
      )}
      {answers.length > 0 && (
        <>
          <Text tone="muted">{intl.formatMessage({ id: "statements.requestAnswers" })}</Text>
          {said(answers)}
        </>
      )}
    </>
  );
}

/**
 * The messages a warning is about, with their times and whether they had a
 * photo, never the photo, or that the hub holds
 * them no more. It names neither who got them nor a conversation, also where
 * this device could find them (moderation protocol section 6).
 */
function MessagesAtFault({ messages }: { messages: NonNullable<Statement["messages"]> }) {
  const intl = useIntl();
  return (
    <>
      <Text variant="label" level={3}>
        {intl.formatMessage({ id: "statements.messagesTitle" })}
      </Text>
      {messages.length === 0 && (
        <Text>{intl.formatMessage({ id: "statements.messagesGone" })}</Text>
      )}
      {messages.map(({ received_at, text, photo }, place) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a decision never changes, so its messages keep their places.
        <View key={place} testID="statement-message">
          {text !== "" && <Text {...UNKNOWN_LANGUAGE}>{shownText(text)}</Text>}
          {photo && <Text>{intl.formatMessage({ id: "statements.messagePhoto" })}</Text>}
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "statements.messageSent" }, { date: dateOf(received_at) })}
          </Text>
        </View>
      ))}
    </>
  );
}

/**
 * The content a statement is about: a comment's text, or a post's text and
 * the alt texts of its images, never the images, with a sentence in the
 * place of each part this version cannot show, and the label of a post that
 * is advertising.
 */
function RemovedContent({
  content,
  ofComment,
  retry,
}: {
  content: ContentOfStatement;
  ofComment: boolean;
  retry: () => void;
}) {
  const intl = useIntl();
  switch (content.kind) {
    case "none":
      return null;
    case "gone":
      return (
        <Text>
          {intl.formatMessage({ id: ofComment ? "statements.commentGone" : "statements.postGone" })}
        </Text>
      );
    case "failed":
      return (
        <ProblemNotice
          problem={content.problem}
          action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: retry }}
        />
      );
    case "comment":
      return content.comment.kind === "text" ? (
        <Text {...languageOf(content.comment.language)} testID="statement-comment-text">
          {content.comment.text}
        </Text>
      ) : (
        <Text>{intl.formatMessage({ id: "statements.commentUnverified" })}</Text>
      );
    case "post":
      break;
  }
  const shown = content.post;
  switch (shown.kind) {
    case "unverified":
      return <Text>{intl.formatMessage({ id: "timeline.unverified" })}</Text>;
    case "text":
      break;
  }
  const date = new Date(shown.publishedAt * 1000);
  const images = shown.parts.some((part) => part.kind === "image");
  const advertising = advertisingOf(shown, intl);
  return (
    <>
      {advertising !== null && <Text variant="label">{advertising}</Text>}
      {shown.parts.map((part, index) =>
        part.kind === "text" ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: a post never changes, so its parts keep their places.
          <Text key={index} {...languageOf(shown.language)} testID="statement-post-text">
            {part.text}
          </Text>
        ) : (
          // biome-ignore lint/suspicious/noArrayIndexKey: a post never changes, so its parts keep their places.
          <Text key={index} tone="muted">
            {part.kind === "unsupported"
              ? intl.formatMessage({ id: "timeline.unsupported" })
              : part.kind === "recording"
                ? recordingWords(part.recording, intl)
                : part.image.altText === ""
                  ? intl.formatMessage({ id: "statements.imageNoAlt" })
                  : intl.formatMessage(
                      { id: "statements.image" },
                      { alt: isolate(part.image.altText) },
                    )}
          </Text>
        ),
      )}
      {images && <Text>{intl.formatMessage({ id: "statements.imagesNotShown" })}</Text>}
      {content.delisted.length > 0 && (
        <Text>{intl.formatMessage({ id: "statements.delisted" })}</Text>
      )}
      <Text tone="muted">
        {shown.language === null
          ? intl.formatMessage({ id: "statements.published" }, { date })
          : intl.formatMessage(
              { id: "statements.publishedIn" },
              { date, language: languageName(shown.language, intl.locale) },
            )}
      </Text>
    </>
  );
}

/** What stands for a video or a recording, which this page does not play. */
function recordingWords({ medium, title, altText }: PostRecording, intl: IntlShape): string {
  if (medium === "sound") {
    return intl.formatMessage({ id: "statements.sound" }, { title: isolate(title) });
  }
  return altText === ""
    ? intl.formatMessage({ id: "statements.videoNoAlt" })
    : intl.formatMessage({ id: "statements.video" }, { alt: isolate(altText) });
}
