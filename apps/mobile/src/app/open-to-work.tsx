import { DirectoryScreen } from "../collaborations/DirectoryScreen";
import { ForAccount } from "../components/ForAccount";

/** The people who are open to work together. "Working together" leads here. */
export default function DirectoryRoute() {
  return <ForAccount>{(api) => <DirectoryScreen api={api} />}</ForAccount>;
}
