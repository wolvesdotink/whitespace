import { useLocalSearchParams } from "expo-router";
import { AreaScreen } from "../../areas/AreaScreen";
import { isAreaId } from "../../areas/areas";
import { ForAccount } from "../../components/ForAccount";
import NotFoundScreen from "../+not-found";

/** The posts about one place, at `/place/<area>`. */
export default function PlaceRoute() {
  const params = useLocalSearchParams<{ area: string }>();
  const id: unknown = params.area;
  if (!isAreaId(id)) return <NotFoundScreen />;
  return <ForAccount>{(api) => <AreaScreen key={id} api={api} id={id} />}</ForAccount>;
}
