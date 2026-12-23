import type { MessageId } from "@whitespace/i18n";
import { Checkbox } from "@whitespace/ui";
import { type ReactNode, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import type { PostImage } from "../images/read";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { ImageStore } from "../state/images";

/**
 * The question before the first request to a person's own computer, for the
 * photo `image` (decision 0005, "Viewers and privacy"). It opens only when
 * the person presses the photo's button, below the photo, and one yes
 * counts for all their photos, videos and recordings there. It closes when
 * the answer was given elsewhere. It is longer than a small window, so what
 * holds it scrolls. `onAsk` and `frameRef` go to `PostPhoto`: while the
 * question is open the photo shows the blur alone, and focus comes back to
 * the photo from the question.
 */
export function useNodeQuestion(store: ImageStore, image: PostImage | null) {
  const get = () => {
    const state = image === null ? null : store.stateOf(image);
    return state?.kind === "asks" ? state.provider : null;
  };
  const provider = useSyncExternalStore(store.subscribe, get, get);
  const { confirming, ask, cancel, trigger } = useConfirmation(
    provider === null ? null : `${image?.account}/${provider}`,
  );
  const question: ReactNode =
    confirming && provider !== null && image !== null ? (
      <NodeQuestion store={store} account={image.account} provider={provider} onNo={cancel} />
    ) : null;
  return { onAsk: confirming ? null : ask, frameRef: trigger, question };
}

/** The question itself. `onYes` runs in the press, once the answer counts. */
export function NodeQuestion({
  store,
  account,
  provider,
  onYes,
  onNo,
}: {
  store: ImageStore;
  account: string;
  provider: string;
  onYes?: () => void;
  onNo: () => void;
}) {
  const { remembers } = store.nodes;
  const intl = useIntl();
  const [always, setAlways] = useState(false);
  const says: MessageId[][] = [
    ["node.ask"],
    ["node.askLearns"],
    ["node.askNo", remembers ? "node.askChange" : "node.askVisitor"],
  ];
  return (
    <Confirm
      question={says
        .map((ids) => ids.map((id) => intl.formatMessage({ id })).join(" "))
        .join("\n\n")}
      confirmLabel={intl.formatMessage({ id: "node.yes" })}
      cancelLabel={intl.formatMessage({ id: "node.notNow" })}
      onConfirm={() => {
        store.nodes.allow(account, provider, always);
        onYes?.();
      }}
      onCancel={onNo}
      inScroll
      {...(remembers && {
        gate: {
          ready: true,
          field: (
            <Checkbox
              label={intl.formatMessage({ id: "node.always" })}
              hint={intl.formatMessage({ id: "node.alwaysHint" })}
              checked={always}
              onChange={setAlways}
            />
          ),
        },
      })}
    />
  );
}
