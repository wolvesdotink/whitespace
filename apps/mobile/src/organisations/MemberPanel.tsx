import { IconButton, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choices } from "../components/Choices";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { BylineView, type TimelineByline } from "../page/Timeline";
import type { Role } from "./api";
import { offers, roleName } from "./roles";
import type { Change } from "./useChange";

/**
 * One member, with a menu of what the person's own role may do to them:
 * give another role, or remove them. Each asks first, in the menu's place;
 * focus goes to the question, and back to the menu's button with it. A
 * question closes when a change fails or one of the two roles changes under
 * it: it may ask for something the person can no longer do or no longer means.
 */
export function MemberPanel({
  byline,
  role,
  own,
  self,
  organisation,
  change: { busy, failed },
  setRole,
  remove,
}: {
  byline: TimelineByline;
  role: Role;
  /** The person's own role. */
  own: Role;
  /** Whether the member is the person themselves. */
  self: boolean;
  organisation: string;
  change: Change;
  /** Both answer whether it went through. */
  setRole: (role: Role) => Promise<boolean>;
  remove: () => Promise<boolean>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  const [asked, setAsked] = useState<Role | "remove">("remove");
  const { confirming, ask, cancel, trigger } = useConfirmation(
    useMemo(() => ({ failed, own, role }), [failed, own, role]),
  );
  const offered = offers(own, role, self);
  const manageable = offered.remove || offered.roles.length > 0;
  const name = isolate(byline.name);
  const question =
    asked === "remove"
      ? intl.formatMessage(
          { id: "organisation.removeConfirm" },
          { name, organisation: isolate(organisation) },
        )
      : intl.formatMessage(
          { id: self ? "organisation.ownRoleConfirm" : "organisation.roleConfirm" },
          {
            name,
            role: roleName(asked, intl),
            means: intl.formatMessage({ id: `organisations.roleMeans.${asked}` }),
          },
        );
  const press = (what: Role | "remove") => {
    setAsked(what);
    ask();
  };
  const confirm = async () => {
    if (!(await (asked === "remove" ? remove() : setRole(asked)))) return;
    cancel();
    setOpen(false);
  };
  return (
    <Panel testID="member">
      <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
        <View style={{ flex: 1, minWidth: 0 }}>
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
          { role: roleName(role, intl) },
        )}
      </Text>
      {open &&
        manageable &&
        (confirming ? (
          <Confirm
            question={question}
            confirmLabel={intl.formatMessage({
              id: asked === "remove" ? "organisation.remove" : "organisation.changeRole",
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
                    label={roleName(option, intl)}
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
                  onPress={() => press("remove")}
                  disabled={busy}
                />
              </View>
            )}
          </>
        ))}
    </Panel>
  );
}
