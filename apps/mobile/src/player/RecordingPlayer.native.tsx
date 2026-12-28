import { useIntl } from "react-intl";
import { UnsupportedCard } from "../page/UnsupportedCard";

/** Whether this build plays videos and sounds. */
export const PLAYS = false;

/** The phone builds have no player yet, so they show the card of a block they cannot show. */
export function RecordingPlayer() {
  return <UnsupportedCard text={useIntl().formatMessage({ id: "timeline.unsupported" })} />;
}
