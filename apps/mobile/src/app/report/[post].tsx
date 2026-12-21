import { useLocalSearchParams } from "expo-router";
import { ReportScreen } from "../../report/ReportScreen";
import type { Subject } from "../../report/report";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * The form that reports a post, at `/report/<post id>`, or a comment under
 * it, at `/report/<post id>?comment=<comment id>`. The address holds the
 * ids, as the post's comments page does, and nothing the person enters.
 */
export default function ReportRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ post: string; comment?: string }>();
  if (api === null) return null;
  const post = Array.isArray(params.post) ? (params.post[0] ?? "") : params.post;
  const comment = Array.isArray(params.comment) ? params.comment[0] : params.comment;
  const subject: Subject =
    comment === undefined ? { kind: "post", post } : { kind: "comment", post, comment };
  return <ReportScreen key={`${post}:${comment ?? ""}`} api={api} subject={subject} />;
}
