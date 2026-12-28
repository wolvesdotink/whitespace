import { Panel } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { ChangeNotice } from "../members/useChange";
import type { AccountApi } from "../session/controller";
import { TopicChoice } from "./TopicChoice";
import { TOPIC_NAMES, type Topic } from "./topics";
import { useAbout } from "./useAbout";

/**
 * What a post's author has under it, or an editor or above under one by
 * `organisation`: the choice of its topic. `onChanged` gets the new one once
 * the hub took it, and `onFailed` hears that the hub may know another one.
 * `named` where nothing else on the screen says which topic it is.
 */
export function PostTopic({
  api,
  post,
  topic,
  organisation,
  named = false,
  onChanged,
  onFailed,
}: {
  api: AccountApi;
  post: string;
  topic: Topic | null;
  organisation?: string | undefined;
  named?: boolean;
  onChanged: (topic: Topic | null) => void;
  onFailed: () => void;
}) {
  const intl = useIntl();
  const { change, choose, buttonRef } = useAbout<Topic | null>({
    api,
    send: (next) => api.setTopic(post, next, organisation),
    changed: "topic.changed",
    onChanged,
    onFailed,
  });
  return (
    <Panel testID="post-topic">
      <TopicChoice
        chosen={
          topic !== null && named
            ? intl.formatMessage(
                { id: "topic.is" },
                { topic: intl.formatMessage({ id: TOPIC_NAMES[topic] }) },
              )
            : intl.formatMessage({ id: topic === null ? "topic.unset" : "topic.yours" })
        }
        editable={!change.busy}
        onChoose={(next) => {
          // A lost answer can have set one that this screen does not know.
          if (next === null || next !== topic) choose(next);
        }}
        buttonRef={buttonRef}
      />
      <ChangeNotice change={change} />
    </Panel>
  );
}
