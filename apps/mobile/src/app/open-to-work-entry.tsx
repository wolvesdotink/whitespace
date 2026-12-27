import { DirectoryEntryScreen } from "../collaborations/DirectoryEntryScreen";
import { ForAccount } from "../components/ForAccount";

/** What the account says of itself among the people open to work together. */
export default function DirectoryEntryRoute() {
  return <ForAccount>{(api) => <DirectoryEntryScreen api={api} />}</ForAccount>;
}
