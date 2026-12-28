import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { CATEGORIES, isCategory, type Subject } from "../report/report";
import type { AccountApi } from "../session/controller";
import { bylinesOf, storesFor } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { Complaint, type KeptText } from "../statements/Complaint";
import { DecisionsPage, type DecisionsWords, say } from "../statements/DecisionsPage";
import type { Lodge, LodgedComplaint } from "../statements/lodgeComplaint";
import { dateOf } from "../statements/sentences";
import {
  linkOf,
  type ReportEntry,
  readReportsPage,
  reportInVoice,
  reportText,
  subjectOf,
  withComplaint,
} from "./reports";

const WORDS: DecisionsWords = {
  title: "reports.title",
  intro: "reports.intro",
  loading: "reports.loading",
  empty: "reports.empty",
  rule: null,
  more: "reports.more",
  loadingMore: "reports.loadingMore",
};

const VOICE_WORDS: DecisionsWords = {
  ...WORDS,
  title: "reports.voice.title",
  intro: "reports.voice.intro",
  empty: "reports.voice.empty",
};

const HEADINGS: Readonly<Record<Subject["kind"], MessageId>> = {
  post: "reports.heading",
  comment: "reports.commentHeading",
  story: "reports.storyHeading",
  profile: "reports.profileHeading",
  organisation: "reports.organisationHeading",
  project: "reports.projectHeading",
  request: "reports.requestHeading",
  messages: "reports.messagesHeading",
};

/**
 * The reports of the account, or of `organisation`, newest first, each with
 * where it stands and, once decided, the redress.
 */
export function ReportsScreen({ api, organisation }: { api: AccountApi; organisation?: string }) {
  const { reports, reportComplaints, announcer } = storesFor(api);
  const [list] = useState(() =>
    organisation === undefined
      ? reports
      : new PagedList<ReportEntry>((cursor) =>
          readReportsPage(api, cursor, (accounts) => bylinesOf(api, accounts), organisation),
        ),
  );
  const voice = organisation !== undefined;
  return (
    <DecisionsPage list={list} words={voice ? VOICE_WORDS : WORDS} testID="reports">
      {(entry) => (
        <ReportPanel
          key={entry.id}
          entry={entry}
          voice={voice}
          lodge={(explanation) =>
            api.lodgeComplaint({ report_id: entry.id }, explanation, organisation)
          }
          kept={{
            read: () => reportComplaints.get(entry.id) ?? "",
            write: (text) => reportComplaints.set(entry.id, text),
            note: "report.stays",
          }}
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
 * One report: what it was about, in the reporter's own terms, with the way
 * there while the content stands, and once decided the form to complain about
 * the decision. It shows nothing of the content itself, which the person
 * reported as harmful (app README, "Decisions").
 */
export function ReportPanel({
  entry,
  voice = false,
  lodge,
  onLodged,
  kept,
}: {
  entry: ReportEntry;
  /** Whether an organisation reported it, for which the reader acts. */
  voice?: boolean;
  lodge: Lodge;
  /** Puts the confirmed complaint where the page keeps the report. */
  onLodged: (complaint: LodgedComplaint) => void;
  /** Where the text of a complaint waits, if somebody is signed in. */
  kept?: KeptText;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { report, profile } = entry;
  const own = reportText(report, Date.now() / 1000);
  const text = voice ? reportInVoice(own) : own;
  const decision = report.decision ?? null;
  const subject = subjectOf(report);
  const link = linkOf(report);
  // Read as a string: a newer hub may send one that the generated types do not name.
  const category: string = report.category;
  return (
    <Panel gap="md" testID="report">
      <Text variant="title" level={2}>
        {intl.formatMessage(
          { id: voice ? "reports.voice.heading" : HEADINGS[subject.kind] },
          { date: dateOf(report.received_at) },
        )}
      </Text>
      {isCategory(category) && (
        <Text>
          {intl.formatMessage(
            { id: voice ? "reports.voice.category" : "reports.category" },
            { category: intl.formatMessage({ id: CATEGORIES[category] }) },
          )}
        </Text>
      )}
      {profile !== undefined && (
        <BylineView
          byline={bylineOf(profile.byline, intl, (handle) =>
            linkTo(pageHref(handle, profile.account)),
          )}
        />
      )}
      {link !== null && (
        <PillButton label={intl.formatMessage({ id: link.label })} {...linkTo(link.href)} />
      )}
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
            {...(kept && { kept })}
          />
          {text.redress.map((line) => (
            <Text key={line.id}>{say(intl, line)}</Text>
          ))}
        </>
      )}
      <Text variant="caption" tone="muted" selectable>
        {intl.formatMessage({ id: "reports.reference" }, { reportId: entry.id })}
      </Text>
    </Panel>
  );
}
