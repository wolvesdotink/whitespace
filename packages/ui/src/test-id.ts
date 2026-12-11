/**
 * The test ID of a part of a component, such as `card-photo` under `card`.
 * Returns no prop when the component has no test ID, which suits
 * `exactOptionalPropertyTypes`.
 */
export function partID(testID: string | undefined, part: string): { testID?: string } {
  return testID === undefined ? {} : { testID: `${testID}-${part}` };
}
