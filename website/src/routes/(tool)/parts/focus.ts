/** Before the list item around `button` goes, moves focus to the same place in the next one, or calls `otherwise`. */
export function focusNext(button: HTMLElement, otherwise: () => void): void {
  const item = button.closest("li");
  const next = item?.nextElementSibling ?? item?.previousElementSibling;
  const target = next?.querySelector<HTMLElement>("button:last-of-type");
  if (target) {
    target.focus();
  } else {
    otherwise();
  }
}
