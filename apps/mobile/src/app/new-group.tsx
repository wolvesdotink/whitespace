import { ForAccount } from "../components/ForAccount";
import { NewGroupScreen } from "../messages/NewGroupScreen";

/** Starts a group, at an address no hub route begins with. */
export default function NewGroupRoute() {
  return <ForAccount>{(api) => <NewGroupScreen api={api} />}</ForAccount>;
}
