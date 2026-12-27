import { useLocalSearchParams } from "expo-router";
import { CollectionScreen } from "../../collections/CollectionScreen";
import { ForAccount } from "../../components/ForAccount";
import NotFoundScreen from "../+not-found";

/** The posts of one collection in Explore, at `/collection/<id>`. */
export default function CollectionRoute() {
  const params = useLocalSearchParams<{ id: string }>();
  const id: unknown = params.id;
  if (typeof id !== "string" || !/^[0-9a-f]{32}$/.test(id)) return <NotFoundScreen />;
  return <ForAccount>{(api) => <CollectionScreen key={id} api={api} id={id} />}</ForAccount>;
}
