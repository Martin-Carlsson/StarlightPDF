/** What is read once, when it is first needed, by key. */
export class Shelf<Key, Value> {
  readonly #asked = new Set<Key>();
  #found: ReadonlyMap<Key, Value> = $state.raw(new Map());

  /** Undefined until it is read. */
  get(key: Key): Value | undefined {
    return this.#found.get(key);
  }

  /** Has `read` give what `key` is of, unless that was asked for. */
  async load(key: Key, read: () => Promise<Value>): Promise<void> {
    if (!this.#asked.has(key)) {
      this.#asked.add(key);
      const value = await read();
      this.#found = new Map([...this.#found, [key, value]]);
    }
  }
}
