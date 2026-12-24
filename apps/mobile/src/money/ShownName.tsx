import { PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { type Other, otherName } from "./other";

/** Says that everybody may learn of a gift, while `shown`, and takes the giver's name off the list. */
export function ShownName({
  api,
  other,
  shown,
  onTaken,
}: {
  api: AccountApi;
  /** Who got the gift. */
  other: NonNullable<Other>;
  shown: boolean;
  /** The hub names the giver no more for anything they gave to `other`. */
  onTaken: () => void;
}) {
  const intl = useIntl();
  const name = isolate(otherName(other, intl));
  // Of an organisation all owners go on reading who gave, of a project all members.
  const to = other.kind === "project" ? "project" : other.byline.kind;
  const { confirming, ask, cancel, close, trigger } = useConfirmation();
  const [asking, setAsking] = useState(false);
  const [taken, setTaken] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const said = useRef<FocusTarget>(null);
  // The button the person pressed is gone, and here stands what it did.
  useEffect(() => {
    if (taken) focus(said.current);
  }, [taken]);
  if (taken) {
    return (
      <View ref={said} tabIndex={-1}>
        <Text>{intl.formatMessage({ id: "money.supporters.taken" }, { name })}</Text>
      </View>
    );
  }
  if (!shown) return null;
  const takeOff = async () => {
    setAsking(true);
    setProblem(null);
    const answer = await api.money.leaveSupporters(other.id);
    setAsking(false);
    if (!answer.ok) return setProblem(answer.problem);
    close();
    setTaken(true);
    onTaken();
  };
  return (
    <>
      <Text>{intl.formatMessage({ id: "money.supporters.named" }, { name })}</Text>
      {confirming ? (
        <Confirm
          question={intl.formatMessage({ id: "money.supporters.takeOffConfirm" }, { name, to })}
          confirmLabel={intl.formatMessage({ id: "money.supporters.takeOff" })}
          cancelLabel={intl.formatMessage({ id: "common.back" })}
          onConfirm={() => void takeOff()}
          onCancel={cancel}
          busy={asking}
          refused={problem && <ProblemNotice problem={problem} />}
          inScroll
        />
      ) : (
        <PillButton
          ref={trigger}
          label={intl.formatMessage({ id: NAMED_LABELS.takeNameOff.label })}
          name={intl.formatMessage({ id: NAMED_LABELS.takeNameOff.name }, { name })}
          onPress={() => {
            setProblem(null);
            ask();
          }}
        />
      )}
    </>
  );
}
