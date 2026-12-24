import { Panel } from "@whitespace/ui";
import { useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { type FocusTarget, refocus } from "../components/focus";
import { ChangeNotice, useChange } from "../members/useChange";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { TopicChoice } from "./TopicChoice";
import { TOPIC_NAMES, type Topic } from "./topics";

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
  const { announcer } = storesFor(api);
  const change = useChange(onFailed);
  const button = useRef<FocusTarget | null>(null);
  const asked = useRef(false);
  // The button is away while the hub is asked, and the browser drops its focus.
  useEffect(() => {
    if (!change.busy && asked.current) refocus(button.current);
  }, [change.busy]);
  const choose = (next: Topic | null) => {
    if (next === topic) return;
    asked.current = true;
    void change.run(
      () => api.setTopic(post, next, organisation),
      () => {
        onChanged(next);
        announcer.say("topic.changed");
      },
    );
  };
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
        onChoose={choose}
        buttonRef={(view) => {
          button.current = view;
        }}
      />
      <ChangeNotice change={change} />
    </Panel>
  );
}
