import { PillButton } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { reportHref } from "../people/routes";

/**
 * The way from another account's post to the form that reports it. Its
 * name says whose post, so a feed's "Report" buttons differ in a screen
 * reader's list of controls. Following it sends nothing.
 */
export function ReportLink({ postId, author }: { postId: string; author: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <PillButton
      testID="report-link"
      label={intl.formatMessage({ id: NAMED_LABELS.report.label })}
      name={intl.formatMessage({ id: NAMED_LABELS.report.name }, { name: isolate(author) })}
      {...linkTo(reportHref(postId))}
    />
  );
}
