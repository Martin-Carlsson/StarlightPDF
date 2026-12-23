/** Before the list item around `button` goes, moves focus to the last button of the next one, or calls `otherwise`. */
export function focusNext(button: HTMLElement, otherwise: () => void): void {
  const item = button.closest("li");
  const next = item?.nextElementSibling ?? item?.previousElementSibling;
  const target = [...(next?.querySelectorAll("button") ?? [])].at(-1);
  if (target) {
    target.focus();
  } else {
    otherwise();
  }
}
