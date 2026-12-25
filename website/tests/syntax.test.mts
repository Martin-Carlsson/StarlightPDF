// The reader of objects in PDF syntax (ISO 32000-2:2020, 7.2, 7.3): what it takes in, and that it refuses all else.
import assert from "node:assert/strict";
import { it } from "node:test";
import { parsed, Unreadable, type Value, within } from "../src/routes/(tool)/syntax.ts";

const LIMIT = 10_000;

function isRefused(text: string): boolean {
  try {
    parsed(text);
    return false;
  } catch (error) {
    return error instanceof Unreadable;
  }
}

/** `value` without what the types say. */
function plain(value: Value): unknown {
  switch (value.kind) {
    case "array":
      return value.items.map(plain);
    case "dictionary":
      return new Map([...value.entries].map(([key, item]) => [key, plain(item)]));
    case "name":
      return `/${value.text}`;
    case "null":
      return null;
    case "reference":
      return { [value.number]: value.generation };
    case "string":
      return value.text;
    default:
      return value.value;
  }
}

const READ: readonly (readonly [text: string, value: unknown])[] = [
  // An empty name is one (7.3.5), so what follows it is its value.
  ["<< / 0 /V 1815 >>", { "": 0, V: 1815 }],
  ["<</ /V/V()>>", { "": "/V", V: "" }],
  ["[/ /A//]", ["/", "/A", "/", "/"]],
  // The examples of 7.3.5.
  ["/Lime#20Green", "/Lime Green"],
  ["/A#42", "/AB"],
  ["/A;Name_With-Various***Characters?", "/A;Name_With-Various***Characters?"],
  // Those of 7.3.4.
  [
    "(Strings can contain balanced parentheses () and special characters ( * ! & } ^ %and so on) .)",
    "Strings can contain balanced parentheses () and special characters ( * ! & } ^ %and so on) .",
  ],
  ["(These \\\ntwo strings \\\r\nare the same.)", "These two strings are the same."],
  ["(one\r\ntwo\rthree)", "one\ntwo\nthree"],
  ["(\\0053\\053\\53\\n\\)\\\\\\q)", "\u00053++\n)\\q"],
  ["<901FA>", "\u0090\u001F\u00A0"],
  ["< 41 4 2 >", "AB"],
  ["[+17 -98 0 34.5 -3.62 4. -.002]", [17, -98, 0, 34.5, -3.62, 4, -0.002]],
  ["[1 0 R 2 3 4 5 R 6]", [{ 1: 0 }, 2, 3, { 4: 5 }, 6]],
  [
    "<< /A << /B [<< /C null >> true] >> /D false >>",
    { A: new Map([["B", [new Map([["C", null]]), true]]]), D: false },
  ],
  // A comment is a space (7.2.4).
  ["<< /A % >> (\n1 % /B\r0 R >> % R", { A: { 1: 0 } }],
];

it("reads each kind of object, by the examples of the standard", { timeout: LIMIT }, () => {
  for (const [text, value] of READ) {
    const expected =
      Object.getPrototypeOf(value) === Object.prototype ? new Map(Object.entries(value as object)) : value;
    assert.deepEqual(plain(parsed(text)), expected, text);
  }
  return Promise.resolve();
});

const REFUSED = [
  "",
  "% only a comment",
  // Either value of a key given twice may count (7.3.7), also by an escape and far down.
  "<< /V 1815 /V () >>",
  "<< /V 1 /#56 1 >>",
  "[<< /A << / 0 / 0 >> >>]",
  "<< /A >>",
  "<< /A 1 /B >>",
  "<< 0 /A >>",
  "<< /A 1",
  "[1 2",
  "[1 >>",
  "]",
  "1 2",
  "<< >> stream",
  "(open",
  "(open \\)",
  "<41",
  "<4G>",
  "a)",
  "{ }",
  "/A#4",
  "/A#00",
  "/\u00E9",
  "0 0 R",
  "1 -0 R",
  "1. 0 R",
  "[1 R]",
  "R",
  "True",
  "1a",
  "--1",
  "1 0 obj",
  "[".repeat(1000) + "]".repeat(1000),
];

it("refuses an object that it cannot tell all of", { timeout: LIMIT }, () => {
  for (const text of REFUSED) {
    assert.equal(isRefused(text), true, text);
  }
  return Promise.resolve();
});

// All are valid, so they are refused for their length: one can take long to read.
it("refuses an object of over 1 MiB, and reads one below", { timeout: LIMIT }, () => {
  const mebibyte = 1_048_576;
  for (const [start, middle, end] of [
    ["<", "4", ">"],
    ["<", " ", ">"],
    ["(", "a", ")"],
    ["(", "\\(", ")"],
    ["[", "0 ", "]"],
    ["[", "()", "]"],
    ["[", "%\n", "]"],
    ["/", "a", ""],
  ] as const) {
    assert.equal(isRefused(start + middle.repeat((8 * mebibyte) / middle.length) + end), true, middle);
  }
  assert.equal(isRefused(`<${"4".repeat(mebibyte - 2)}>`), false);
  assert.equal(isRefused(`[${"0 ".repeat(mebibyte / 2 - 1)}]`), false);
  return Promise.resolve();
});

it("gives all that is in an object, at any depth", { timeout: LIMIT }, () => {
  const value = parsed("<< /IRT 4 0 R /A << /S /Hide /T [5 0 R (6 0 R)] >> /A#20 7 1 R % 8 0 R\n>>");
  const numbers = [...within(value)].flatMap((part) => (part.kind === "reference" ? part.number : []));
  assert.deepEqual(numbers, [4, 5, 7]);
  return Promise.resolve();
});
