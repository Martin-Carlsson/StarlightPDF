const LIST = new Intl.ListFormat("en");
const NAMED = 3;

/** The names of `files`: the first three, then how many more. */
export function namesOf(files: readonly { readonly name: string }[]): string {
  const names = files.slice(0, NAMED).map(({ name }) => name);
  return LIST.format(files.length > NAMED ? [...names, `${files.length - NAMED} more`] : names);
}
