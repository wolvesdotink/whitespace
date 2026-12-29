import type { MessageId } from "@whitespace/i18n";
import { IconButton, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choices } from "../components/Choices";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { BylineView, type TimelineByline } from "../page/Timeline";
import type { Offers, RoleWords } from "./roles";
import type { Change } from "./useChange";

/** The role of which a page has one: giving it takes it from the giver, who `leaves` with another. */
export type HandOver<R extends string> = {
  readonly role: R;
  readonly leaves: R;
  /** `question` takes the member's `name` and the page's as `from`, `done` the `name`. */
  readonly question: MessageId;
  readonly confirm: MessageId;
  readonly done: MessageId;
};

/**
 * One member, with a menu of what the person's own role may do to them:
 * give another role, or remove them; none without either. Each asks first, in the menu's place;
 * focus goes to the question, and back to the menu's button with it. A
 * question closes when a change fails or one of the two roles changes under
 * it: it may ask for something the person can no longer do or no longer means.
 */
export function MemberPanel<R extends string>({
  byline,
  role,
  hidden,
  own,
  website,
  self,
  offered,
  words,
  from,
  handOver,
  change: { busy, failed },
  setRole,
  remove,
  held,
  givesUp,
}: {
  byline: TimelineByline;
  role: R;
  /** Whether the member hides the membership. The page says it of the person's own. */
  hidden: boolean;
  /** The person's own role. */
  own: R;
  /** Of an organisation, whose name another can have too: a question about it says both. */
  website: string | null;
  /** Whether the member is the person themselves, and not an organisation they act for. */
  self: boolean;
  offered: Offers<R>;
  words: RoleWords<R>;
  /** The name of what they are a member of. */
  from: string;
  handOver?: HandOver<R> | undefined;
  change: Change;
  /** Both answer whether it went through. */
  setRole: (role: R) => Promise<boolean>;
  remove: () => Promise<boolean>;
  /** From when a new device can remove a member with a share of the money, and whether this one has it. */
  held?: { readonly until: Date; readonly getsMoney: () => Promise<boolean> } | undefined;
  /** See `MemberScreen`. */
  givesUp?: ((role: R) => Promise<MessageId | null>) | undefined;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  const [asked, setAsked] = useState<R | null>(null);
  const { confirming, askAfter, further, cancel, trigger } = useConfirmation(
    useMemo(() => ({ failed, own, role }), [failed, own, role]),
  );
  const manageable = offered.remove || offered.roles.length > 0;
  const name = isolate(byline.name);
  const handsOver = asked !== null && asked === handOver?.role;
  const asks: MessageId =
    asked === null
      ? "organisation.removeConfirm"
      : handsOver
        ? handOver.question
        : self
          ? "organisation.ownRoleConfirm"
          : "organisation.roleConfirm";
  const values = {
    name: website === null ? name : `${name} (${isolate(website)})`,
    from: isolate(from),
    date: held?.until,
    ...(asked !== null && { role: words.name(asked, intl), means: words.means(asked, intl) }),
  };
  const question = (further === null ? [asks] : [asks, further])
    .map((id) => intl.formatMessage({ id }, values))
    .join(" ");
  const press = (what: R | null) => {
    setAsked(what);
    if (what === null)
      void askAfter(
        held && (async () => ((await held.getsMoney()) ? "project.removeLater" : null)),
      );
    else void askAfter(self && givesUp ? () => givesUp(what) : undefined);
  };
  const confirm = async () => {
    if (!(await (asked === null ? remove() : setRole(asked)))) return;
    cancel();
    setOpen(false);
  };
  return (
    <Panel testID="member">
      {/* The menu goes below a name that would have less than this width beside it. */}
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          alignItems: "center",
          gap: theme.space.sm,
        }}
      >
        <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 160, minWidth: 0 }}>
          <BylineView byline={byline} />
        </View>
        {manageable && (
          <IconButton
            ref={trigger}
            icon="more"
            label={intl.formatMessage({ id: "organisation.memberMenu" }, { name })}
            expanded={open}
            onPress={() => {
              setOpen(!open);
              if (confirming) cancel();
            }}
            disabled={busy}
          />
        )}
      </View>
      <Text tone="muted">
        {intl.formatMessage(
          { id: self ? "organisations.ownRole" : "organisation.role" },
          { role: words.name(role, intl) },
        )}
      </Text>
      {hidden && !self && (
        <Text tone="muted">{intl.formatMessage({ id: "organisation.memberHidden" })}</Text>
      )}
      {open &&
        manageable &&
        (confirming ? (
          <Confirm
            question={question}
            confirmLabel={intl.formatMessage({
              id:
                asked === null
                  ? "organisation.remove"
                  : handsOver
                    ? handOver.confirm
                    : "organisation.changeRole",
            })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => void confirm()}
            onCancel={cancel}
            busy={busy}
          />
        ) : (
          <>
            {offered.roles.length > 0 && (
              <Choices
                testID="member-roles"
                question={intl.formatMessage({ id: "organisation.changeRoleTo" })}
              >
                {offered.roles.map((option) => (
                  <PillButton
                    key={option}
                    label={words.name(option, intl)}
                    onPress={() => press(option)}
                    disabled={busy}
                  />
                ))}
              </Choices>
            )}
            {offered.remove && (
              <View style={{ flexDirection: "row" }}>
                <PillButton
                  label={intl.formatMessage({ id: "organisation.remove" })}
                  onPress={() => press(null)}
                  disabled={busy}
                />
              </View>
            )}
          </>
        ))}
    </Panel>
  );
}
