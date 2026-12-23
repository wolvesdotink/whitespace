import { Notice, type NoticeProps } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { messageOf, type Problem } from "../session/problems";
import { wayOut } from "./wayOut";

export type ProblemNoticeProps = {
  problem: Problem;
  /**
   * A way out, such as trying again, and its button's ref for a screen that
   * moves focus to it. `wayOut` replaces it where it cannot help.
   */
  action?: NoticeProps["action"];
  testID?: string;
};

/** What went wrong, in the person's language. Never a code, a status or a stack. */
export function ProblemNotice({ problem, action, testID }: ProblemNoticeProps) {
  const intl = useIntl();
  const { id, values } = messageOf(problem);
  return (
    <Notice
      text={intl.formatMessage({ id }, values)}
      {...(action !== undefined && { action: wayOut(problem, action, intl) })}
      {...(testID !== undefined && { testID })}
    />
  );
}
