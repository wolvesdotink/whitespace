import { useIntl } from "react-intl";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { AboutScreen } from "./AboutScreen";
import { TOPIC_NAMES, type Topic } from "./topics";

/** Everybody's posts with one topic, the newest first. */
export function TopicScreen({ api, topic }: { api: AccountApi; topic: Topic }) {
  const intl = useIntl();
  const leave = useLeave("/explore");
  const name = intl.formatMessage({ id: TOPIC_NAMES[topic] });
  return (
    <AboutScreen
      api={api}
      testID="topic"
      name={name}
      label={intl.formatMessage({ id: "topic.is" }, { topic: name })}
      rule={intl.formatMessage({ id: "topic.rule" })}
      empty={intl.formatMessage({ id: "topic.empty" })}
      read={(cursor) => api.readTopic(topic, cursor)}
      leave={leave}
    />
  );
}
