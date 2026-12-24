// The one reader of objects written as PDF syntax (ISO 32000-2:2020, 7.2, 7.3), for what the library does not tell. It
// takes in all of an object or throws `Unreadable`: nothing is skipped or guessed.
import type { ObjectId } from "starlightpdf";

export interface Dictionary {
  readonly entries: ReadonlyMap<string, Value>;
  readonly kind: "dictionary";
}

export interface Reference extends ObjectId {
  readonly kind: "reference";
}

export type Value =
  | Dictionary
  | Reference
  | { readonly items: readonly Value[]; readonly kind: "array" }
  | { readonly kind: "boolean"; readonly value: boolean }
  /** Its bytes, each as a character. */
  | { readonly kind: "name" | "string"; readonly text: string }
  | { readonly kind: "null" }
  | { readonly kind: "number"; readonly value: number };

export interface Token {
  /** A mark is a bracket. */
  readonly kind: "keyword" | "mark" | "name" | "number" | "string";
  /** Without escapes. */
  readonly text: string;
}

/** Something that cannot be told of the object read. */
export class Unreadable extends Error {
  override readonly name = "Unreadable";
}

const SPACES: ReadonlySet<string | undefined> = new Set("\0\t\n\f\r ");
const DELIMITERS: ReadonlySet<string | undefined> = new Set("()<>[]{}/%");
const EOL = /[\n\r]/gu;
const HEX = /^[\dA-Fa-f]*$/u;
const NUMBER = /^[-+]?(?:\d+\.?\d*|\.\d+)$/u;
const WHOLE = /^\d{1,10}$/u;
const OCTAL = /[0-7]{1,3}/uy;
/** A `#` and what must follow it (7.3.5): two digits, not of the null character. */
const ESCAPED = /#(?<digits>(?!00)[\dA-Fa-f]{2})?/gu;
const PRINTABLE = /^[!-~]*$/u;
/** What a character after a backslash stands for; any other is itself (7.3.4.2). */
const ESCAPES: Readonly<Record<string, string>> = { "\n": "", b: "\b", f: "\f", n: "\n", r: "\r", t: "\t" };
const [BASE_8, BASE_16, BYTE] = [8, 16, 256];
/** How deep objects are in each other at most. */
const DEPTH = 64;

function byte(digits: string, base: number): string {
  return String.fromCharCode(Number.parseInt(digits, base) % BYTE);
}

/** The string in parentheses at `start` of `text`, and where it ends (7.3.4.2). */
function literal(text: string, start: number): [string, number] {
  let [at, depth, found] = [start + 1, 1, ""];
  while (at < text.length) {
    let next = text.charAt(at);
    at += 1;
    if (next === "\r") {
      // Every end of a line is a line feed.
      at += text[at] === "\n" ? 1 : 0;
      next = "\n";
    }
    if (next === "\\") {
      OCTAL.lastIndex = at;
      const [digits] = OCTAL.exec(text) ?? [];
      next = text.slice(at, at + 2) === "\r\n" ? "\r\n" : text.charAt(at);
      at += digits?.length ?? next.length;
      next = digits === undefined ? next.replace(EOL, "\n").slice(-1) : byte(digits, BASE_8);
      found += digits === undefined ? (ESCAPES[next] ?? next) : next;
    } else {
      depth += { "(": 1, ")": -1 }[next] ?? 0;
      if (depth === 0) {
        return [found, at];
      }
      found += next;
    }
  }
  throw new Unreadable();
}

/** The string in angle brackets at `start` of `text`, and where it ends (7.3.4.3). */
function hexadecimal(text: string, start: number): [string, number] {
  const end = text.indexOf(">", start);
  const digits = [...text.slice(start + 1, end)].filter((digit) => !SPACES.has(digit)).join("");
  if (end < 0 || !HEX.test(digits)) {
    throw new Unreadable();
  }
  const bytes = Array.from({ length: Math.ceil(digits.length / 2) }, (_, index) =>
    byte(digits.slice(2 * index, 2 * index + 2).padEnd(2, "0"), BASE_16),
  );
  return [bytes.join(""), end + 1];
}

function nameOf(written: string): string {
  if (!PRINTABLE.test(written)) {
    throw new Unreadable();
  }
  return written.replace(ESCAPED, (_, digits: string | undefined) => {
    if (digits === undefined) {
      throw new Unreadable();
    }
    return byte(digits, BASE_16);
  });
}

/** The tokens of `text`, whose characters are bytes: of an object, or of a content stream (7.2, 7.8.2). */
export function tokensOf(text: string): Token[] {
  const tokens: Token[] = [];
  let at = 0;
  while (at < text.length) {
    const [first, second] = [text.charAt(at), text.charAt(at + 1)];
    if (SPACES.has(first)) {
      at += 1;
    } else if (first === "%") {
      EOL.lastIndex = at;
      at = EOL.exec(text)?.index ?? text.length;
    } else if (first === "[" || first === "]") {
      tokens.push({ kind: "mark", text: first });
      at += 1;
    } else if ((first === "<" || first === ">") && first === second) {
      tokens.push({ kind: "mark", text: first + second });
      at += 2;
    } else if (first === "(" || first === "<") {
      const [found, end] = first === "(" ? literal(text, at) : hexadecimal(text, at);
      tokens.push({ kind: "string", text: found });
      at = end;
    } else {
      const start = first === "/" ? at + 1 : at;
      let end = start;
      while (end < text.length && !SPACES.has(text[end]) && !DELIMITERS.has(text[end])) {
        end += 1;
      }
      const word = text.slice(start, end);
      if (first === "/") {
        // It may be empty.
        tokens.push({ kind: "name", text: nameOf(word) });
      } else if (word === "") {
        throw new Unreadable();
      } else {
        tokens.push({ kind: NUMBER.test(word) ? "number" : "keyword", text: word });
      }
      at = end;
    }
  }
  return tokens;
}

function is(token: Token | undefined, kind: Token["kind"], text: string): boolean {
  return token?.kind === kind && token.text === text;
}

/** The reference whose first token is at `at` of `tokens` (7.3.10); null if there is none. */
function referenceAt(tokens: readonly Token[], at: number): Reference | null {
  const [number, generation, end] = tokens.slice(at, at + 3);
  if (!is(end, "keyword", "R")) {
    return null;
  }
  const isOne = [number, generation].every((token) => token?.kind === "number" && WHOLE.test(token.text));
  const found = { generation: Number(generation?.text), kind: "reference", number: Number(number?.text) } as const;
  return isOne && found.number > 0 ? found : null;
}

/** All that the object written as `text` refers to, at any depth. */
export function referencesIn(text: string): Reference[] {
  const tokens = tokensOf(text);
  return tokens.flatMap((token, index) => {
    if (!is(token, "keyword", "R")) {
      return [];
    }
    const found = index < 2 ? null : referenceAt(tokens, index - 2);
    if (found === null) {
      throw new Unreadable();
    }
    return [found];
  });
}

/** The value at `start` of `tokens`, and where it ends. */
function valueAt(tokens: readonly Token[], start: number, depth: number): [Value, number] {
  const token = tokens[start];
  const next = start + 1;
  if (token === undefined || depth > DEPTH) {
    throw new Unreadable();
  }
  if (token.kind === "name" || token.kind === "string") {
    return [{ kind: token.kind, text: token.text }, next];
  }
  if (token.kind === "number") {
    const reference = referenceAt(tokens, start);
    return reference ? [reference, start + 3] : [{ kind: "number", value: Number(token.text) }, next];
  }
  if (is(token, "mark", "[")) {
    const items: Value[] = [];
    let at = next;
    while (!is(tokens[at], "mark", "]")) {
      const [item, end] = valueAt(tokens, at, depth + 1);
      items.push(item);
      at = end;
    }
    return [{ items, kind: "array" }, at + 1];
  }
  if (is(token, "mark", "<<")) {
    const entries = new Map<string, Value>();
    let at = next;
    while (!is(tokens[at], "mark", ">>")) {
      const key = tokens[at];
      // Of a key given twice, either value may count (7.3.7).
      if (key?.kind !== "name" || entries.has(key.text)) {
        throw new Unreadable();
      }
      const [value, end] = valueAt(tokens, at + 1, depth + 1);
      entries.set(key.text, value);
      at = end;
    }
    return [{ entries, kind: "dictionary" }, at + 1];
  }
  if (is(token, "keyword", "null")) {
    return [{ kind: "null" }, next];
  }
  if (is(token, "keyword", "true") || is(token, "keyword", "false")) {
    return [{ kind: "boolean", value: token.text === "true" }, next];
  }
  throw new Unreadable();
}

/** The object written as `text`, and nothing after it. */
export function parsed(text: string): Value {
  const tokens = tokensOf(text);
  const [value, end] = valueAt(tokens, 0, 0);
  if (end !== tokens.length) {
    throw new Unreadable();
  }
  return value;
}
