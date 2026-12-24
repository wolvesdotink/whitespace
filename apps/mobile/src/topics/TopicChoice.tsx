import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { Choice } from "../components/Choice";
import type { FocusTarget } from "../components/focus";
import { TOPIC_NAMES, TOPICS, type Topic } from "./topics";

/** The choice of a post's topic, or of none, with what it means for the post in Explore. */
export function TopicChoice({
  chosen,
  editable,
  onChoose,
  buttonRef,
  blockRef,
}: {
  /** The sentence of what is chosen. */
  chosen: string;
  editable: boolean;
  onChoose: (topic: Topic | null) => void;
  buttonRef?: (view: FocusTarget | null) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  return (
    <Choice
      testID="topics"
      chosen={chosen}
      change={intl.formatMessage({ id: "topic.change" })}
      choices={[...TOPICS, null].map((key) => ({
        key,
        label: intl.formatMessage({ id: key === null ? "topic.none" : TOPIC_NAMES[key] }),
      }))}
      editable={editable}
      onChoose={onChoose}
      {...(buttonRef !== undefined && { buttonRef })}
      {...(blockRef !== undefined && { blockRef })}
    >
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "topic.why" })}
      </Text>
    </Choice>
  );
}
