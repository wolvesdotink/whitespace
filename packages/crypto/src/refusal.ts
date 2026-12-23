/** Whether a status says that the provider does not serve the object, and not that it cannot answer now. */
export function refusal(attempt: {
  readonly outcome: string;
  readonly status: number | null;
}): boolean {
  const { outcome, status } = attempt;
  return outcome === "status" && status !== null && status < 500 && status !== 429;
}
