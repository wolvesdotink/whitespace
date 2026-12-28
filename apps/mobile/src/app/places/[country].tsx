import { useLocalSearchParams } from "expo-router";
import { AreasScreen } from "../../areas/AreasScreen";
import { isAreaId } from "../../areas/areas";
import { ForAccount } from "../../components/ForAccount";
import NotFoundScreen from "../+not-found";

/** The regions and towns of one country, at `/places/<country>`. */
export default function CountryRoute() {
  const params = useLocalSearchParams<{ country: string }>();
  const country: unknown = params.country;
  if (!isAreaId(country)) return <NotFoundScreen />;
  return (
    <ForAccount>{(api) => <AreasScreen key={country} api={api} country={country} />}</ForAccount>
  );
}
