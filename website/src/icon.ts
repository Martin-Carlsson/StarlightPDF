/** The markup of `svg`, a Phosphor icon imported with `?raw`, hidden from assistive technology. */
export function icon(svg: string, name = "icon"): string {
  return svg.replace("<svg", `<svg class="${name}" aria-hidden="true"`);
}
