/**
 * What `read` gives, held as state, for an option of a tooltip or a field that may go while it has the focus: UI SDK then
 * reads the option once more, and Svelte warns of a derived value that changed with what removes it.
 */
export function steady<Value>(read: () => Value): () => Value {
  let value = $state.raw(read());
  // Once what has the option goes, this no longer runs.
  $effect(() => {
    value = read();
  });
  return () => value;
}
