// Whether a PDF's form can be filled, asked again of one that the device kept without a sure answer.
import { asksFillable, type PdfSource } from "./source.ts";

/** What the library said since the page was opened, by the ids of the sources. */
let told: ReadonlyMap<string, boolean> = $state.raw(new Map());

/** A new map each time there is more. */
export function toldForms(): ReadonlyMap<string, boolean> {
  return told;
}

/** Whether `source` has a field that can be filled; until that is known too, as the editor says why not. */
export function isFillable({ fillable, id }: PdfSource): boolean {
  return told.get(id) ?? fillable ?? true;
}

/** Asks the library about `source`, if need be; one that cannot be read now is asked about next time. */
export async function learnForm(source: PdfSource): Promise<void> {
  if (source.fillable === null) {
    const answer = await asksFillable(source).catch(() => null);
    if (answer !== null) {
      told = new Map([...told, [source.id, answer]]);
    }
  }
}
