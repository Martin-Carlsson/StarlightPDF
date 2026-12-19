// A node:test reporter: per test, one line "test <name> ... ok|FAILED|ignored", <name> its parents' and its own joined by " > ".

/** The fields of node:test's events read here. */
interface Event {
  readonly type: string;
  readonly data: {
    readonly details?: { readonly type?: string };
    readonly name: string;
    readonly nesting: number;
    readonly skip?: unknown;
    readonly todo?: unknown;
  };
}

export default async function* reporter(events: AsyncIterable<Event>): AsyncGenerator<string> {
  /** The names of the tests started at each nesting level; Node reports one file at a time. */
  const path: string[] = [];
  for await (const { type, data } of events) {
    if (type === "test:start") {
      path.length = data.nesting;
      path.push(data.name);
    } else if ((type === "test:pass" || type === "test:fail") && data.details?.type !== "suite") {
      path.length = data.nesting;
      const result =
        data.skip !== undefined || data.todo !== undefined ? "ignored" : type === "test:fail" ? "FAILED" : "ok";
      yield `test ${[...path, data.name].join(" > ")} ... ${result}\n`;
    }
  }
}
