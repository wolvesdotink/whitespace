import { useLocalSearchParams } from "expo-router";
import { ReportScreen } from "../../../report/ReportScreen";
import { keptReport } from "../../../report/report";
import { useAccountApi } from "../../../session/SessionProvider";

/**
 * The form that reports a story, at `/report/story/<story id>`. With
 * `?about=mention` its reasons begin with words about the mention of the reader.
 */
export default function ReportStoryRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ story: string; about?: string }>();
  if (api === null) return null;
  const story = Array.isArray(params.story) ? (params.story[0] ?? "") : params.story;
  return (
    <ReportScreen
      key={`${api.account}/${story}`}
      api={api}
      subject={{ kind: "story", story }}
      kept={keptReport(api, `story:${story}`)}
      {...(params.about === "mention" && { begins: "report.mentionBegins" as const })}
    />
  );
}
