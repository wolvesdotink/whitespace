import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { legalHref } from "../legal/routes";
import { useLinkTo } from "../navigation/useLinkTo";
import type { Subject } from "../report/report";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { PagedList } from "../state/pagedList";
import { Complaint } from "../statements/Complaint";
import { DecisionsPage, type DecisionsWords, say } from "../statements/DecisionsPage";
import { dateOf, type Line } from "../statements/sentences";
import { type ReportEntry, reportText, subjectOf } from "./reports";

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
  const list = storesFor(api).reports;
  return (
    <DecisionsPage list={list} words={WORDS} testID="reports">
      {(entry) => <ReportPanel key={entry.id} own={{ api, list }} entry={entry} />}
    </DecisionsPage>
  );
}

/**
 * One report, once decided with the form to complain about the decision on
 * one of the account's `own`, or with the way to the contact page. It names
 * what was reported by id and reads nothing of it: the hub sends no more,
 * the app has no page for one post, and the person reported it as harmful
 * (app README, "Decisions").
 */
export function ReportPanel({
  own,
  entry,
}: {
  own?: { api: AccountApi; list: PagedList<ReportEntry> };
  entry: ReportEntry;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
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
          {decision.complaint.state === "by_contact" && (
            <>
              {text.complaint?.lines.map((line) => (
                <Text key={line.id}>{say(intl, line)}</Text>
              ))}
              <PillButton
                label={intl.formatMessage({ id: "legal.contact" })}
                {...linkTo(legalHref("contact"))}
              />
            </>
          )}
          {own !== undefined && (
            <Complaint
              api={own.api}
              about={{ report_id: entry.id }}
              complaint={decision.complaint}
              name={intl.formatMessage(
                { id: NAMED_LABELS.complainReport.name },
                { date: dateOf(report.received_at) },
              )}
              onLodged={(complaint) =>
                own.list.update(entry.id, (current) => ({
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
          )}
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
