import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { languageName } from "../compose/rules";
import { isolate } from "../i18n/isolate";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { PagedList } from "../state/pagedList";
import { Complaint } from "./Complaint";
import { DecisionsPage, type DecisionsWords, say } from "./DecisionsPage";
import type { PostOfStatement, StatementEntry } from "./read";
import { statementText } from "./sentences";

/**
 * The language of text whose language the app does not know, such as a
 * moderator's explanation: the empty value of HTML's `lang`, so a screen
 * reader does not read it as the app's language. React Native's types do
 * not name `lang`, which react-native-web passes on to the element.
 */
const UNKNOWN_LANGUAGE: Record<string, unknown> = { lang: "" };

function languageOf(language: string | null): Record<string, unknown> {
  return language === null ? UNKNOWN_LANGUAGE : { lang: language };
}

const WORDS: DecisionsWords = {
  title: "statements.title",
  intro: "statements.intro",
  loading: "statements.loading",
  empty: "statements.empty",
  more: "statements.more",
  loadingMore: "statements.loadingMore",
};

/** The statements of reasons about the account's posts, each with its post and the redress. */
export function StatementsScreen({ api }: { api: AccountApi }) {
  const list = storesFor(api).statements;
  return (
    <DecisionsPage list={list} words={WORDS} testID="statements">
      {(entry) => <StatementPanel key={entry.id} api={api} entry={entry} list={list} />}
    </DecisionsPage>
  );
}

function StatementPanel({
  api,
  entry,
  list,
}: {
  api: AccountApi;
  entry: StatementEntry;
  list: PagedList<StatementEntry>;
}) {
  const intl = useIntl();
  const text = statementText(entry.statement);
  const date = new Date(entry.statement.decided_at * 1000);
  return (
    <Panel gap="md" testID="statement">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "statements.heading" }, { date })}
      </Text>
      {!text.complete && <Text>{intl.formatMessage({ id: "statements.incomplete" })}</Text>}
      {text.decision.map((line) => (
        <Text key={line.id}>{say(intl, line)}</Text>
      ))}
      <Text tone="muted">{intl.formatMessage({ id: "statements.explanationLabel" })}</Text>
      <Text {...UNKNOWN_LANGUAGE} testID="statement-explanation">
        {text.explanation}
      </Text>
      {text.facts.map((line) => (
        <Text key={line.id}>{say(intl, line)}</Text>
      ))}
      {entry.post.kind !== "none" && (
        <>
          <Text variant="label" level={3}>
            {intl.formatMessage({ id: "statements.postTitle" })}
          </Text>
          <RemovedPost post={entry.post} retry={() => void list.refresh()} />
        </>
      )}
      <Text variant="label" level={3}>
        {intl.formatMessage({ id: "statements.redressTitle" })}
      </Text>
      <Complaint
        api={api}
        about={{ case_id: entry.id }}
        complaint={entry.statement.complaint}
        decidedAt={entry.statement.decided_at}
        onLodged={(complaint) =>
          list.update(entry.id, (current) => ({
            ...current,
            statement: { ...current.statement, complaint },
          }))
        }
        sentence={text.complaint === null ? null : say(intl, text.complaint)}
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

/** The post a statement is about: its text and the alt texts of its images, never the images. */
function RemovedPost({ post, retry }: { post: PostOfStatement; retry: () => void }) {
  const intl = useIntl();
  switch (post.kind) {
    case "none":
      return null;
    case "gone":
      return <Text>{intl.formatMessage({ id: "statements.postGone" })}</Text>;
    case "failed":
      return (
        <ProblemNotice
          problem={post.problem}
          action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: retry }}
        />
      );
    case "read":
      break;
  }
  const shown = post.post;
  switch (shown.kind) {
    case "unverified":
      return <Text>{intl.formatMessage({ id: "timeline.unverified" })}</Text>;
    case "unsupported":
      return <Text>{intl.formatMessage({ id: "timeline.unsupported" })}</Text>;
    case "text":
      break;
  }
  const date = new Date(shown.publishedAt * 1000);
  const images = shown.parts.some((part) => part.kind === "image");
  return (
    <>
      {shown.parts.map((part, index) =>
        part.kind === "text" ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: a post never changes, so its parts keep their places.
          <Text key={index} {...languageOf(shown.language)} testID="statement-post-text">
            {part.text}
          </Text>
        ) : (
          // biome-ignore lint/suspicious/noArrayIndexKey: a post never changes, so its parts keep their places.
          <Text key={index} tone="muted">
            {part.image.altText === ""
              ? intl.formatMessage({ id: "statements.imageNoAlt" })
              : intl.formatMessage(
                  { id: "statements.image" },
                  { alt: isolate(part.image.altText) },
                )}
          </Text>
        ),
      )}
      {images && <Text>{intl.formatMessage({ id: "statements.imagesNotShown" })}</Text>}
      {post.delisted.length > 0 && <Text>{intl.formatMessage({ id: "statements.delisted" })}</Text>}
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
