import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { NAMED_LABELS } from "../i18n/namedLabels";
import type { Subject } from "../report/report";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { Complaint } from "../statements/Complaint";
import { DecisionsPage, type DecisionsWords, say } from "../statements/DecisionsPage";
import type { Lodge, LodgedComplaint } from "../statements/lodgeComplaint";
import { dateOf, type Line } from "../statements/sentences";
import { type ReportEntry, reportText, subjectOf, withComplaint } from "./reports";

const WORDS: DecisionsWords = {
  title: "reports.title",
  intro: "reports.intro",
  loading: "reports.loading",
  empty: "reports.empty",
  more: "reports.more",
  loadingMore: "reports.loadingMore",
};

const HEADINGS: Readonly<Record<Subject["kind"], MessageId>> = {
  post: "reports.heading",
  comment: "reports.commentHeading",
  story: "reports.storyHeading",
  profile: "reports.profileHeading",
  organisation: "reports.organisationHeading",
};

/** What a report names, by its ids. */
function namedBy(subject: Subject): readonly Line[] {
  switch (subject.kind) {
    case "post":
      return [{ id: "reports.post", values: { postId: subject.post } }];
    case "comment":
      return [
        { id: "reports.comment", values: { commentId: subject.comment } },
        { id: "reports.commentPost", values: { postId: subject.post } },
      ];
    case "story":
      return [{ id: "reports.story", values: { storyId: subject.story } }];
    case "profile":
      return subject.account === ""
        ? []
        : [{ id: "reports.profile", values: { account: subject.account } }];
    case "organisation":
      return [{ id: "reports.organisation", values: { organisationId: subject.organisation } }];
  }
}

/** The account's reports, newest first, each with where it stands and, once decided, the redress. */
export function ReportsScreen({ api }: { api: AccountApi }) {
  const { reports: list, announcer } = storesFor(api);
  return (
    <DecisionsPage list={list} words={WORDS} testID="reports">
      {(entry) => (
        <ReportPanel
          key={entry.id}
          entry={entry}
          lodge={(explanation) => api.lodgeComplaint({ report_id: entry.id }, explanation)}
          onLodged={(complaint) => {
            list.update(entry.id, (current) => withComplaint(current, complaint));
            announcer.say("complaint.received");
          }}
        />
      )}
    </DecisionsPage>
  );
}

/**
 * One report, once decided with the form to complain about the decision. It
 * names what was reported by id and reads nothing of it: the hub sends no more,
 * the app has no page for one post, and the person reported it as harmful
 * (app README, "Decisions").
 */
export function ReportPanel({
  entry,
  lodge,
  onLodged,
}: {
  entry: ReportEntry;
  lodge: Lodge;
  /** Puts the confirmed complaint where the page keeps the report. */
  onLodged: (complaint: LodgedComplaint) => void;
}) {
  const intl = useIntl();
  const { report } = entry;
  const text = reportText(report);
  const decision = report.decision ?? null;
  const subject = subjectOf(report);
  return (
    <Panel gap="md" testID="report">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: HEADINGS[subject.kind] }, { date: dateOf(report.received_at) })}
      </Text>
      {!text.complete && <Text>{intl.formatMessage({ id: "statements.incomplete" })}</Text>}
      {text.status.map((line) => (
        <Text key={line.id}>{say(intl, line)}</Text>
      ))}
      {decision !== null && (
        <>
          <Text variant="label" level={3}>
            {intl.formatMessage({ id: "statements.redressTitle" })}
          </Text>
          <Complaint
            lodge={lodge}
            complaint={decision.complaint}
            name={intl.formatMessage(
              { id: NAMED_LABELS.complainReport.name },
              { date: dateOf(report.received_at) },
            )}
            onLodged={onLodged}
            text={text.complaint}
          />
          {text.redress.map((line) => (
            <Text key={line.id}>{say(intl, line)}</Text>
          ))}
        </>
      )}
      {namedBy(subject).map((line) => (
        <Text key={line.id} variant="caption" tone="muted" selectable>
          {say(intl, line)}
        </Text>
      ))}
      <Text variant="caption" tone="muted" selectable>
        {intl.formatMessage({ id: "reports.reference" }, { reportId: entry.id })}
      </Text>
    </Panel>
  );
}
