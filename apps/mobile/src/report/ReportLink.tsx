import { IconButton, PillButton } from "@whitespace/ui";
import type { Href } from "expo-router";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { commentsHref, reportHref } from "../people/routes";
import { PostMenu, type PostMenuProps } from "../profile/PostMenu";
import { openReportHref } from "./openReport";

/**
 * The menu of another account's post, with the way to the form that reports
 * it. On a page, `links` come before that, and `onDelete` takes the post off
 * it, where the account may.
 */
export function ReportMenu({
  postId,
  author,
  links = [],
  ...takeOff
}: { postId: string; author: string } & PostMenuProps) {
  const intl = useIntl();
  const { label, name } = NAMED_LABELS.report;
  return (
    <PostMenu
      {...takeOff}
      links={[
        ...links,
        {
          href: reportHref(postId),
          label: intl.formatMessage({ id: label }),
          name: intl.formatMessage({ id: name }, { name: isolate(author) }),
        },
      ]}
    />
  );
}

/**
 * The way from another account's comment to the form that reports it. Its
 * name says whose comment, so a list's "Report" buttons differ in a screen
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
  commentId: string;
  author: string;
  visitor?: boolean;
}) {
  return (
    <ReportPageLink
      href={
        visitor
          ? openReportHref(commentsHref(postId, undefined, commentId))
          : reportHref(postId, commentId)
      }
      labels="reportComment"
      name={author}
      short
    />
  );
}

/** The way to the report form at `href`. `name` says whose content, which page or which request it reports. */
export function ReportPageLink({
  href,
  labels,
  name,
  short = false,
}: {
  href: Href;
  labels:
    | "reportComment"
    | "reportProfile"
    | "reportOrganisation"
    | "reportProject"
    | "reportRequest";
  name: string;
  /** Shows the flag alone, for one of many entries of a list. */
  short?: boolean;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const words = NAMED_LABELS[labels];
  if (short) {
    return (
      <IconButton
        testID="report-link"
        icon="flag"
        label={intl.formatMessage({ id: words.name }, { name: isolate(name) })}
        {...linkTo(href)}
      />
    );
  }
  return (
    <PillButton
      testID="report-link"
      label={intl.formatMessage({ id: words.label })}
      name={intl.formatMessage({ id: words.name }, { name: isolate(name) })}
      {...linkTo(href)}
    />
  );
}
