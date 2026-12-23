import type { MessageId } from "@whitespace/i18n";
import { VOICES_OFFERED } from "../members/offered";
import type { AccountApi } from "../session/controller";

/**
 * `warning`, for the question before something after which this device can no
 * longer shut others out of `organisation`, or without one of any, if it can
 * now. It asks no hub, so the words leave open whether another device can.
 */
export async function ifDecides(
  { voice }: AccountApi,
  warning: MessageId,
  organisation?: string,
): Promise<MessageId | null> {
  if (!VOICES_OFFERED) return null;
  const decides = await voice.readDecides(organisation);
  return decides.ok && decides.value ? warning : null;
}
