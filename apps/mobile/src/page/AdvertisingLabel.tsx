import type { ReactElement } from "react";
import { useLinkTo } from "../navigation/useLinkTo";
import { organisationPageHref } from "../organisations/routes";
import { MarkLine } from "./MarkLine";

type Label = { text: string; testID: string };

/**
 * The line above a post or a story that says it is advertising, one link to the
 * page of `payer`, the organisation it names, if it names one.
 */
export function AdvertisingLabel({ payer, ...label }: Label & { payer: string | undefined }) {
  return payer === undefined ? (
    <MarkLine {...label} page={undefined} />
  ) : (
    <PayerLink {...label} payer={payer} />
  );
}

function PayerLink({ payer, ...label }: Label & { payer: string }): ReactElement {
  const linkTo = useLinkTo();
  return <MarkLine {...label} page={linkTo(organisationPageHref(payer))} />;
}
