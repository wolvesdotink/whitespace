import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { TopicScreen } from "../../topics/TopicScreen";
import { isTopic } from "../../topics/topics";
import NotFoundScreen from "../+not-found";

/** The posts of one topic, at `/topic/<topic>`. */
export default function TopicRoute() {
  const params = useLocalSearchParams<{ topic: string }>();
  const topic: unknown = params.topic;
  if (!isTopic(topic)) return <NotFoundScreen />;
  return <ForAccount>{(api) => <TopicScreen key={topic} api={api} topic={topic} />}</ForAccount>;
}
