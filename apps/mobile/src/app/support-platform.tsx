import { ForAccount } from "../components/ForAccount";
import { SupportScreen } from "../money/SupportScreen";

/** Gives money to the platform itself. The cost page leads here. */
export default function SupportPlatformRoute() {
  return <ForAccount>{(api) => <SupportScreen api={api} kind="platform" />}</ForAccount>;
}
