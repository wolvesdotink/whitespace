import { PillButton } from "@whitespace/ui";
import { useEffect, useRef } from "react";
import { type FocusTarget, refocus } from "../components/focus";

/**
 * A button for something that the hub answers. It is off while the page is
 * `busy`, which drops the focus on the web, and takes it back afterwards if
 * nothing else has it.
 */
export function AskingButton({
  busy,
  off = false,
  onPress,
  ...button
}: {
  label: string;
  name?: string;
  variant?: "primary";
  busy: boolean;
  /** Whether there is nothing to ask for yet. */
  off?: boolean;
  onPress: () => void;
}) {
  const view = useRef<FocusTarget>(null);
  const pressed = useRef(false);
  useEffect(() => {
    if (busy || !pressed.current) return;
    pressed.current = false;
    refocus(view.current);
  }, [busy]);
  return (
    <PillButton
      {...button}
      ref={view}
      disabled={busy || off}
      onPress={() => {
        pressed.current = true;
        onPress();
      }}
    />
  );
}
