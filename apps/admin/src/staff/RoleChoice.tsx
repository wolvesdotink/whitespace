import type { StaffRole } from "@whitespace/crypto";
import { Checkbox, Text, useTheme } from "@whitespace/ui";
import { View } from "react-native";
import { useText } from "../i18n";
import { ROLES } from "./enrol";

/**
 * The roles of `ROLES` as checkboxes, each with its name and the sentence
 * of what it can and cannot do, under `label`. The enrolment form and the
 * change of a member's roles both choose roles with it.
 */
export function RoleChoice({
  label,
  chosen,
  onChange,
  error,
  disabled,
}: {
  label: string;
  chosen: readonly StaffRole[];
  onChange: (roles: readonly StaffRole[]) => void;
  error?: string;
  disabled: boolean;
}) {
  const t = useText();
  const theme = useTheme();
  return (
    <View role="group" aria-label={label} style={{ gap: theme.space.xs }}>
      <Text variant="label">{label}</Text>
      {ROLES.map((role) => (
        <View key={role}>
          <Checkbox
            label={t(`role.${role}`)}
            checked={chosen.includes(role)}
            onChange={(on) =>
              onChange(on ? [...chosen, role] : chosen.filter((held) => held !== role))
            }
            disabled={disabled}
          />
          <Text variant="caption">{t(`role_does.${role}`)}</Text>
        </View>
      ))}
      {error !== undefined && (
        <Text variant="caption" role="alert">
          {error}
        </Text>
      )}
    </View>
  );
}
