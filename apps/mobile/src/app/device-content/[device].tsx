import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { PublishedScreen } from "../../devices/PublishedScreen";

/** What a device of the account published, at `/device-content/<key id>`. */
export default function DeviceContentRoute() {
  const { device } = useLocalSearchParams<{ device: string }>();
  const id = Array.isArray(device) ? (device[0] ?? "") : device;
  return <ForAccount>{(api) => <PublishedScreen key={id} api={api} device={id} />}</ForAccount>;
}
