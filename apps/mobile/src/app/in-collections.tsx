import { OwnCollectionsScreen } from "../collections/OwnCollections";
import { ForAccount } from "../components/ForAccount";

/** The collections in Explore that show a post of the account. The account screen and the notification lead here. */
export default function InCollectionsRoute() {
  return <ForAccount>{(api) => <OwnCollectionsScreen api={api} />}</ForAccount>;
}
