import { Notice, type NoticeProps } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { messageOf, type Problem } from "../session/problems";
import { decisionBehind, wayOut } from "./wayOut";

export type ProblemNoticeProps = {
  problem: Problem;
  /**
   * A way out, such as trying again, and its button's ref for a screen that
   * moves focus to it. Where trying again cannot help, `wayOut` leads to the
   * decision behind the problem, also without one.
   */
  action?: NoticeProps["action"];
  testID?: string;
};

/** What went wrong, in the person's language. Never a code, a status or a stack. */
export function ProblemNotice({ problem, action, testID }: ProblemNoticeProps) {
  const intl = useIntl();
  const { id, values } = messageOf(problem);
  const way = action === undefined ? decisionBehind(problem, intl) : wayOut(problem, action, intl);
  return (
    <Notice
      text={intl.formatMessage({ id }, values)}
      {...(way !== null && { action: way })}
      {...(testID !== undefined && { testID })}
    />
  );
}
