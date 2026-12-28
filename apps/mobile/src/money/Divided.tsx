import { Text, useTheme } from "@whitespace/ui";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { formatRate } from "../costs/format";
import { nameOf } from "../people/PeopleList";
import type { AccountApi, Outcome } from "../session/controller";
import { type Byline, bylinesOf } from "../state/accountStores";
import type { Split, Terms } from "./api";

/**
 * How the money of a project is divided, with the names of who gets a share.
 * Supporters read only the shares that members accepted.
 */
export type Divided = Pick<Split, "of" | "fund" | "fund_record"> & {
  readonly shares: readonly (Split["shares"][number] & { readonly accepted?: boolean })[];
  readonly names: ReadonlyMap<string, Byline>;
};

/** A share as its part of the sum of all, in percent. */
export function partOf(intl: IntlShape, share: number, of: number): string {
  const part = formatRate(intl, (share * 10_000) / of);
  const isNothing = share > 0 && part === formatRate(intl, 0);
  return isNothing ? intl.formatMessage({ id: "money.project.nearlyNothing" }) : part;
}

/** The terms of a project with how its money is divided, `null` if the owner hides it. */
export async function readDivided(
  api: AccountApi,
  project: string,
): Promise<Outcome<(Terms & { readonly divided: Divided | null }) | null>> {
  const terms = await api.money.readProjectTerms(project);
  if (!terms.ok || terms.value === null) return terms.ok ? { ok: true, value: null } : terms;
  const { split, ...rest } = terms.value;
  if (split === null) return { ok: true, value: { ...rest, divided: null } };
  const names = await bylinesOf(
    api,
    split.shares.flatMap(({ member }) => member ?? []),
  );
  return { ok: true, value: { ...rest, divided: { ...split, names } } };
}

/** Who gets which part of a gift to a project. The payments README asks for the last two sentences. */
export function DividedPart({ divided }: { divided: Divided | null }) {
  const intl = useIntl();
  const theme = useTheme();
  if (divided === null) return <Text>{intl.formatMessage({ id: "money.project.hidden" })}</Text>;
  const { shares, fund, of, names } = divided;
  // Without shares, all of it is the fund's.
  const part = (share: number) => (of === 0 ? partOf(intl, 1, 1) : partOf(intl, share, of));
  return (
    <View testID="divided" style={{ gap: theme.space.sm }}>
      <Text variant="label">{intl.formatMessage({ id: "money.project.divided" })}</Text>
      {shares.map(({ member, share, accepted }, index) => {
        const byline = names.get(member ?? "");
        // Members read `accepted`, and there the hub names everybody who is still in the project.
        const nobody = accepted === undefined ? "hiddenMember" : "formerMember";
        const name = byline
          ? nameOf(byline, intl)
          : intl.formatMessage({ id: `money.project.${nobody}` });
        const waits = accepted === false && member != null;
        return (
          <Text key={member ?? `hidden-${index}`}>
            {intl.formatMessage(
              { id: waits ? "money.shares.partWaits" : "money.project.part" },
              { name, part: part(share) },
            )}
          </Text>
        );
      })}
      {(fund > 0 || of === 0) && (
        <Text>
          {intl.formatMessage(
            { id: "money.project.part" },
            { name: intl.formatMessage({ id: "money.project.theFund" }), part: part(fund) },
          )}
        </Text>
      )}
      <Text>{intl.formatMessage({ id: "money.project.fundMeans" })}</Text>
    </View>
  );
}
