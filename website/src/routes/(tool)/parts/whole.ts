/** What is wrong with a whole number from `min`, to `max` if given; null while its field is empty. */
export function wholeProblem(value: number | null, min: number, max = Number.POSITIVE_INFINITY): string | undefined {
  if (value !== null && Number.isInteger(value) && value >= min && value <= max) {
    return;
  }
  return max === Number.POSITIVE_INFINITY
    ? `Enter a whole number, ${min} or more`
    : `Enter a whole number from ${min} to ${max}`;
}

/** For a `NumberInput`, which would round what was typed once the user leaves it. */
export function keepTyped(_value: number | null, details: { readonly reason: string; cancel: () => void }): void {
  if (details.reason === "input-commit") {
    details.cancel();
  }
}
