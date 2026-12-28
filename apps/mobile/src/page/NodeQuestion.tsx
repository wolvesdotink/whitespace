import type { MessageId } from "@whitespace/i18n";
import { Checkbox, PillButton, Text, useTheme } from "@whitespace/ui";
import { type ReactNode, type RefObject, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import type { PostImage } from "../images/read";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { ImageStore } from "../state/images";

/**
 * What stands below the photo `image` when it lies on a computer its author
 * chose (decision 0005, "Viewers and privacy" and "The relay"). At a hub
 * without a relay that is the question before the first request to that
 * computer. It opens only when the person presses the photo's button, and
 * one yes counts for all their photos, videos and recordings there. It
 * closes when the answer was given elsewhere. At a hub with a relay it is
 * how the photo loads and the other way (`NodeWay`): with `alone`, for a
 * photo that has the screen to itself, else only once the relay failed.
 * What the hub refused is not offered: it was deleted, or is for others.
 * Both are longer than a small window, so what holds them scrolls. `onAsk`
 * and `frameRef` go to `PostPhoto`: while the question is open the photo
 * shows the blur alone, and focus comes back to the photo.
 */
export function useNodeQuestion(store: ImageStore, image: PostImage | null, alone = false) {
  const get = () => {
    const state = image === null ? null : store.stateOf(image);
    return state?.kind === "asks" ? state.provider : null;
  };
  const provider = useSyncExternalStore(store.subscribe, get, get);
  const getNode = () => {
    if (image === null) return null;
    const state = store.stateOf(image);
    const failure = state.kind === "failed" ? state.failure : null;
    if (failure === "missing" || failure === "signed_in_only") return null;
    return alone || failure === "not_relayed" ? store.nodeOf(image) : null;
  };
  const node = useSyncExternalStore(store.subscribe, getNode, getNode);
  const { confirming, ask, cancel, trigger } = useConfirmation(
    provider === null ? null : `${image?.account}/${provider}`,
  );
  let question: ReactNode = null;
  if (image !== null && provider !== null) {
    if (confirming) {
      question = (
        <NodeQuestion store={store} account={image.account} provider={provider} onNo={cancel} />
      );
    }
  } else if (image !== null && node !== null && store.wayOf(image.account, node) !== null) {
    const place = { store, account: image.account, provider: node, frameRef: trigger };
    question = <NodeWay key={`${image.account}/${node}`} {...place} />;
  }
  return { onAsk: confirming ? null : ask, frameRef: trigger, question };
}

/**
 * How the photos of `account` at the computer `provider` load, what that way
 * means, and the way to change it. The change to loading directly asks
 * first. Focus goes to the photo after it, since this can leave with the
 * press.
 */
function NodeWay({
  store,
  account,
  provider,
  frameRef,
}: {
  store: ImageStore;
  account: string;
  provider: string;
  frameRef: RefObject<FocusTarget | null>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const get = () => store.wayOf(account, provider);
  const way = useSyncExternalStore(store.subscribe, get, get);
  const { confirming, ask, cancel, trigger } = useConfirmation(way);
  if (way === null) return null;
  if (confirming) {
    return (
      <NodeQuestion
        store={store}
        account={account}
        provider={provider}
        relayed
        onYes={() => focus(frameRef.current)}
        onNo={cancel}
      />
    );
  }
  const direct = way === "direct";
  return (
    <View style={{ gap: theme.space.sm }} testID="node-way">
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: direct ? "node.wayDirect" : "node.wayRelay" })}
      </Text>
      <View style={{ flexDirection: "row" }}>
        <PillButton
          ref={trigger}
          label={intl.formatMessage({ id: direct ? "node.askAgain" : "node.direct" })}
          onPress={() => {
            if (!direct) return ask();
            store.nodes.forget(account);
            focus(frameRef.current);
          }}
        />
      </View>
    </View>
  );
}

/**
 * The question itself. `relayed` says that everything comes through the hub
 * until the answer, or why that failed. `onYes` runs in the press, once the answer counts.
 */
export function NodeQuestion({
  store,
  account,
  provider,
  relayed = false,
  onYes,
  onNo,
}: {
  store: ImageStore;
  account: string;
  provider: string;
  relayed?: boolean | string;
  onYes?: () => void;
  onNo: () => void;
}) {
  const { remembers } = store.nodes;
  const intl = useIntl();
  const [always, setAlways] = useState(false);
  const says: MessageId[][] = [
    [relayed === false ? "node.ask" : "node.askDirect"],
    ["node.askLearns"],
    [
      relayed === false ? "node.askNo" : "node.askRelay",
      remembers ? "node.askChange" : "node.askVisitor",
    ],
  ];
  return (
    <Confirm
      question={[
        ...(typeof relayed === "string" ? [relayed] : []),
        ...says.map((ids) => ids.map((id) => intl.formatMessage({ id })).join(" ")),
      ].join("\n\n")}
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
