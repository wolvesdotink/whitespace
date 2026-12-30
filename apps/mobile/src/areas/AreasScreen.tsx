import { PillButton, Text } from "@whitespace/ui";
import { useCallback, useMemo } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import { Opening } from "../places/Opening";
import type { AccountApi } from "../session/controller";
import { AreaScreen } from "./AreaScreen";
import { AreaPills, AreaSearch } from "./AreaSearch";
import { type Area, type Areas, areaHref, areasHref, atlasOf, readAreas } from "./areas";

/**
 * The places that posts can be about: the countries, or with `country` the
 * regions and towns of one. Those with posts stand first. A place with none
 * inside shows its posts.
 */
export function AreasScreen({ api, country }: { api: AccountApi; country?: string }) {
  const leave = useLeave(country === undefined ? "/explore" : "/places");
  return (
    <Opening
      testID="areas"
      back={leave}
      loading="area.loading"
      read={useCallback(() => readAreas(api), [api])}
    >
      {(list) => <List api={api} list={list} country={country} leave={leave} />}
    </Opening>
  );
}

function List({
  api,
  list: { areas, with_posts },
  country: id,
  leave,
}: {
  api: AccountApi;
  list: Areas;
  country: string | undefined;
  leave: () => void;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const atlas = useMemo(() => atlasOf(areas, intl), [areas, intl]);
  const country = (id !== undefined && atlas.find(id)) || null;
  const all = atlas.under(country);
  if (country !== null && all.length === 0) return <AreaScreen api={api} id={country.id} />;
  const withPosts = all.filter((area) => with_posts.includes(area.id));
  const rest = all.filter((area) => !withPosts.includes(area));
  const press = (area: Area) => {
    const opens = area.within == null && areas.some(({ within }) => within === area.id);
    return linkTo(opens ? areasHref(area.id) : areaHref(area.id));
  };
  const place = country === null ? "" : atlas.name(country);
  return (
    <ActionScreen testID="areas" back={leave}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: country === null ? "area.title" : "area.inside" }, { place })}
      </Text>
      {country === null ? (
        <Text>{intl.formatMessage({ id: id === undefined ? "area.what" : "area.gone" })}</Text>
      ) : (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: "area.all" }, { place })}
            {...linkTo(areaHref(country.id))}
          />
        </View>
      )}
      <AreaSearch atlas={atlas} country={country} press={press}>
        {withPosts.length > 0 && (
          <>
            <Text variant="title" level={2}>
              {intl.formatMessage({ id: "area.withPosts" })}
            </Text>
            <AreaPills
              testID="areas-with-posts"
              areas={withPosts}
              label={atlas.name}
              press={press}
            />
          </>
        )}
        <Text variant="title" level={2}>
          {intl.formatMessage(
            { id: "area.rest" },
            { some: `${withPosts.length > 0}`, of: country === null ? "countries" : "inside" },
          )}
        </Text>
        <AreaPills testID="areas-rest" areas={rest} label={atlas.name} press={press} />
      </AreaSearch>
    </ActionScreen>
  );
}
