import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { NAMED_LABELS } from "../i18n/namedLabels";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { PagedList } from "../state/pagedList";
import { Complaint } from "../statements/Complaint";
import { DecisionsPage, type DecisionsWords, say } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { commentOf, type ReportEntry, reportText } from "./reports";

const WORDS: DecisionsWords = {
  title: "reports.title",
  intro: "reports.intro",
  loading: "reports.loading",
  empty: "reports.empty",
  more: "reports.more",
  loadingMore: "reports.loadingMore",
};

/** The account's reports, newest first, each with where it stands and, once decided, the redress. */
export function ReportsScreen({ api }: { api: AccountApi }) {
  const list = storesFor(api).reports;
  return (
    <DecisionsPage list={list} words={WORDS} testID="reports">
      {(entry) => <ReportPanel key={entry.id} api={api} entry={entry} list={list} />}
    </DecisionsPage>
  );
}

/**
 * One report of a post or of a comment. It names the post, and the comment,
 * by id and reads nothing of them: the hub sends no more, the app has no
 * page for one post, and the person reported it as harmful (app README,
 * "Decisions").
 */
function ReportPanel({
  api,
  entry,
  list,
}: {
  api: AccountApi;
  entry: ReportEntry;
  list: PagedList<ReportEntry>;
}) {
  const intl = useIntl();
  const { report } = entry;
  const text = reportText(report);
  const decision = report.decision ?? null;
  const comment = commentOf(report);
  return (
    <Panel gap="md" testID="report">
      <Text variant="title" level={2}>
        {intl.formatMessage(
          { id: comment === null ? "reports.heading" : "reports.commentHeading" },
          { date: dateOf(report.received_at) },
        )}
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
            api={api}
            about={{ report_id: entry.id }}
            complaint={decision.complaint}
            name={intl.formatMessage(
              { id: NAMED_LABELS.complainReport.name },
              { date: dateOf(report.received_at) },
            )}
            onLodged={(complaint) =>
              list.update(entry.id, (current) => ({
                ...current,
                report: {
                  ...current.report,
                  decision: current.report.decision
                    ? { ...current.report.decision, complaint }
                    : null,
                },
              }))
            }
            text={text.complaint}
          />
          {text.redress.map((line) => (
            <Text key={line.id}>{say(intl, line)}</Text>
          ))}
        </>
      )}
      {comment !== null && (
        <Text variant="caption" tone="muted" selectable>
          {intl.formatMessage({ id: "reports.comment" }, { commentId: comment })}
        </Text>
      )}
      <Text variant="caption" tone="muted" selectable>
        {intl.formatMessage(
          { id: comment === null ? "reports.post" : "reports.commentPost" },
          { postId: report.post_id },
        )}
      </Text>
      <Text variant="caption" tone="muted" selectable>
        {intl.formatMessage({ id: "reports.reference" }, { reportId: entry.id })}
      </Text>
    </Panel>
  );
}
