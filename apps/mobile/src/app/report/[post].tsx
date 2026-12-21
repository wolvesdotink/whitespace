import { useLocalSearchParams } from "expo-router";
import { ReportScreen } from "../../report/ReportScreen";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * The form that reports a post, at `/report/<post id>`. The address holds
 * the post id, as the post's comments page does, and nothing the person
 * enters.
 */
export default function ReportRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ post: string }>();
  if (api === null) return null;
  const post = Array.isArray(params.post) ? (params.post[0] ?? "") : params.post;
  return <ReportScreen key={post} api={api} post={post} />;
}
