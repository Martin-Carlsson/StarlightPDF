/** One value of a distinguished name (RFC 4514, 2): up to a comma or plus that no backslash precedes. */
const PART = /(?<key>[^=,+]+)=(?<value>(?:\\.|[^\\,+])*)/gsu;
/** Bytes of UTF-8 in hexadecimal, or a character as it is (2.4). */
const ESCAPED = /(?<bytes>(?:\\[\dA-Fa-f]{2})+)|\\(?<character>.)/gsu;

function unescaped(value: string): string {
  return value.replaceAll(ESCAPED, (_, bytes: string | undefined, character: string | undefined) =>
    bytes === undefined ? (character ?? "") : new TextDecoder().decode(Uint8Array.fromHex(bytes.replaceAll("\\", ""))),
  );
}

/** The common name and the organization in `subject`, a certificate's; empty if it has none. */
export function namesIn(subject: string): { readonly name: string; readonly organization: string } {
  const parts = new Map(
    [...subject.matchAll(PART)].map(({ groups }) => [groups?.["key"] ?? "", unescaped(groups?.["value"] ?? "")]),
  );
  return { name: parts.get("CN") ?? "", organization: parts.get("O") ?? "" };
}
