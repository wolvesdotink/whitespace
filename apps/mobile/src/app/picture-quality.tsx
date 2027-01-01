import { QualityScreen } from "../account/Quality";
import { ForAccount } from "../components/ForAccount";

/** How good photos and videos look on this device. The account screen leads here. */
export default function PictureQualityScreen() {
  return <ForAccount>{(api) => <QualityScreen api={api} />}</ForAccount>;
}
