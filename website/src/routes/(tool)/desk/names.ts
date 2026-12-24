import { baseName } from "../library.ts";
import type { DeskFile } from "./file.ts";

const NUMBER = / \(\d+\)$/u;

/** What names that are one to macOS and Windows have in common. */
function keyOf(name: string): string {
  return name.normalize().toLowerCase();
}

/** `name`, numbered if `taken`, which holds keys, has it. */
function unique(name: string, taken: ReadonlySet<string>): string {
  const base = baseName(name);
  const extension = name.slice(base.length);
  const plain = base.replace(NUMBER, "");
  // A number of a copy, not one that is part of the name.
  const start = taken.has(keyOf(`${plain}${extension}`)) ? plain : base;
  let found = name;
  for (let number = 2; taken.has(keyOf(found)); number += 1) {
    found = `${start} (${number})${extension}`;
  }
  return found;
}

/** `files` with the names that are new, against `before`, numbered where another has them. */
export function distinct(files: readonly DeskFile[], before: readonly DeskFile[]): DeskFile[] {
  const names = new Map(before.map(({ id, name }) => [id, name]));
  const taken = new Set(files.filter(({ id, name }) => names.get(id) === name).map(({ name }) => keyOf(name)));
  return files.map((file) => {
    if (names.get(file.id) === file.name) {
      return file;
    }
    const name = unique(file.name, taken);
    taken.add(keyOf(name));
    return name === file.name ? file : { ...file, name };
  });
}

/** `count` of `noun`, as text. */
export function counted(count: number, noun: string, nouns = `${noun}s`): string {
  return `${count} ${count === 1 ? noun : nouns}`;
}
