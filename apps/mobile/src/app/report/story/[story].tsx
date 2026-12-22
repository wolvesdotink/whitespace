import { useLocalSearchParams } from "expo-router";
import { ReportScreen } from "../../../report/ReportScreen";
import { useAccountApi } from "../../../session/SessionProvider";

/** The form that reports a story, at `/report/story/<story id>`. */
export default function ReportStoryRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ story: string }>();
  if (api === null) return null;
  const story = Array.isArray(params.story) ? (params.story[0] ?? "") : params.story;
  return (
    <ReportScreen key={`${api.account}/${story}`} api={api} subject={{ kind: "story", story }} />
  );
}
