import { PillButton } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { commentsHref, reportHref } from "../people/routes";
import { openReportHref } from "./openReport";

/**
 * The way from another account's post, or with `commentId` from its
 * comment under the post, to the form that reports it. Its name says
 * whose post or comment, so a list's "Report" buttons differ in a screen
 * reader's list of controls. Following it sends nothing. A `visitor` gets
 * the form for people without an account.
 */
export function ReportLink({
  postId,
  commentId,
  author,
  visitor = false,
}: {
  postId: string;
  commentId?: string;
  author: string;
  visitor?: boolean;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const labels = commentId === undefined ? NAMED_LABELS.report : NAMED_LABELS.reportComment;
  return (
    <PillButton
      testID="report-link"
      label={intl.formatMessage({ id: labels.label })}
      name={intl.formatMessage({ id: labels.name }, { name: isolate(author) })}
      {...linkTo(
        visitor
          ? openReportHref(commentsHref(postId, undefined, commentId))
          : reportHref(postId, commentId),
      )}
    />
  );
}
