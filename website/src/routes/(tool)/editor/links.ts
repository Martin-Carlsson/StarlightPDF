/** The schemes of addresses that a link may have here. */
const SCHEMES: ReadonlySet<string> = new Set(["http:", "https:", "mailto:", "tel:"]);
const SCRIPT = "javascript:";
/** A scheme (RFC 3986, 3.1), or a host with its port. */
const SCHEME = /^[a-z][a-z\d+.-]*:/iu;
const PORT = /^(?:localhost|[^/?#:@]+\.[^/?#:@]+):\d+(?:[/?#]|$)/iu;
const EMAIL = /^[^\s/:?#@]+@[^\s/:?#@]+\.[^\s/:?#@]+$/u;
const PAGE = /^#page=(?<page>[1-9]\d*)(?:&.*)?$/u;
const DOTTED = /[^.]\.[^.]|^localhost$|^\[/u;

/** What a link to `typed` leads to, or why it cannot be. */
export function addressOf(typed: string): { readonly target: string } | { readonly why: string } {
  const text = typed.trim();
  if (text === "") {
    return { why: "Enter an address" };
  }
  if (EMAIL.test(text)) {
    return { target: `mailto:${text}` };
  }
  // The browser reads one with line breaks or tabs in it as without.
  const all = text.replace(/\s/gu, "");
  const bare = !SCHEME.test(all) || PORT.test(all);
  const url = URL.parse(bare ? `https://${text}` : text);
  if (url?.protocol === SCRIPT) {
    return { why: "A link cannot run a script" };
  }
  if (!url || (bare && url.username !== "") || (url.protocol.startsWith("http") && !DOTTED.test(url.hostname))) {
    return { why: "This is not a web address" };
  }
  return SCHEMES.has(url.protocol)
    ? { target: url.href }
    : { why: "Only web, email and phone addresses work, like https://example.com" };
}

/** `target` with the page it leads to, if it does, as `now` gives for its number; null if it gives 0. */
export function movedTarget(target: string, now: (page: number) => number): string | null {
  const page = PAGE.exec(target)?.groups?.["page"];
  if (page === undefined) {
    return target;
  }
  const moved = now(Number(page));
  return moved > 0 ? target.replace(page, String(moved)) : null;
}

/** As `addressOf`, for a link in a file of `pages` pages, which may lead to one, like `#page=2`. */
export function targetOf(typed: string, pages: number): { readonly target: string } | { readonly why: string } {
  const text = typed.trim();
  if (!text.startsWith("#")) {
    return addressOf(text);
  }
  const page = Number(PAGE.exec(text)?.groups?.["page"]);
  return page <= pages ? { target: text } : { why: `Enter #page= and a number from 1 to ${pages}, or an address` };
}
