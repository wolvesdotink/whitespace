import { useLocalSearchParams } from "expo-router";
import { LegalScreen } from "../../legal/LegalScreen";
import { legalDocumentOf } from "../../legal/routes";
import NotFoundScreen from "../+not-found";

/**
 * One of the operator's legal texts. Public: open to everyone, signed in or
 * not, during onboarding too, and its address works on its own.
 */
export default function LegalRoute() {
  const params = useLocalSearchParams<{ document: string }>();
  const known = legalDocumentOf(params.document);
  if (known === undefined) return <NotFoundScreen />;
  const [document, title] = known;
  return <LegalScreen key={document} document={document} title={title} />;
}
