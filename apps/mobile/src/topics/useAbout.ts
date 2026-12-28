import type { MessageId } from "@whitespace/i18n";
import { useEffect, useRef } from "react";
import { type FocusTarget, refocus } from "../components/focus";
import { useChange } from "../members/useChange";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";

/**
 * What the hub says of a post beside its signed words, which its author
 * changes under it: each choice goes to the hub at once. `onChanged` gets the
 * new one once the hub took it, and `onFailed` hears that the hub may know
 * another one.
 */
export function useAbout<T>({
  api,
  send,
  changed,
  onChanged,
  onFailed,
}: {
  api: AccountApi;
  send: (next: T) => Promise<Outcome<null>>;
  /** What the app says once the hub took it. */
  changed: MessageId;
  onChanged: (next: T) => void;
  onFailed: () => void;
}) {
  const { announcer } = storesFor(api);
  const change = useChange(onFailed);
  const button = useRef<FocusTarget | null>(null);
  const asked = useRef(false);
  // The button is away while the hub is asked, and the browser drops its focus.
  useEffect(() => {
    if (!change.busy && asked.current) refocus(button.current);
  }, [change.busy]);
  const choose = (next: T) => {
    asked.current = true;
    void change.run(
      () => send(next),
      () => {
        onChanged(next);
        announcer.say(changed);
      },
    );
  };
  const buttonRef = (view: FocusTarget | null) => {
    button.current = view;
  };
  return { change, choose, buttonRef };
}
