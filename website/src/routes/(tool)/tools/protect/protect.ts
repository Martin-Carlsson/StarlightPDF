import type { Cipher, Permission } from "starlightpdf";
import { build, remade } from "../../desk/build.ts";
import type { DeskFile } from "../../desk/file.ts";
import type { Job } from "../../job.svelte.ts";
import { failedWith, loadLibrary } from "../../library.ts";
import { named, refusedOf } from "../characters.ts";
import { eachFile, type Failure } from "../in-file.ts";

export type Strength = Extract<Cipher, "Aes128" | "Aes256">;

/** How many bytes of a password count (ISO 32000-2:2020, 7.6.4.3.2 step a, 7.6.4.3.3): others would open it too. */
const LONGEST: Readonly<Record<Strength, number>> = { Aes128: 32, Aes256: 127 };

/** Whoever opens a file with the one would have all rights (7.6.4.1). */
export const SAME = "Use two different passwords";

export interface Protection {
  readonly cipher: Strength;
  /** What those without `owner` may not do. */
  readonly denied: readonly Permission[];
  /** Opens a file without `denied`; empty for none. */
  readonly owner: string;
  /** Opens a file; empty if none is needed. */
  readonly user: string;
}

/** Whether `cipher` takes `password`. */
async function takes(cipher: Strength, password: string): Promise<boolean> {
  const library = await loadLibrary();
  const trial = await library.Document.create();
  try {
    await trial.insertBlankPage();
    await trial.save(await library.Sink.inMemory(), null, { cipher, userPassword: password });
    return true;
  } catch (error) {
    if (await failedWith(error, "InvalidArgument")) {
      return false;
    }
    throw error;
  } finally {
    await trial.close();
  }
}

/** Whether `one` and `other` are one password to `cipher`, which normalises them and may leave out what is too long. */
export async function isSame(cipher: Strength, one: string, other: string): Promise<boolean> {
  if (one === other) {
    return true;
  }
  const library = await loadLibrary();
  const trial = await library.Document.create();
  const sink = await library.Sink.inMemory();
  try {
    await trial.insertBlankPage();
    await trial.save(sink, null, { cipher, userPassword: one });
  } finally {
    await trial.close();
  }
  try {
    const source = await library.Source.fromBytes(await sink.takeBytes());
    await (await library.Document.open(source, null, { password: other })).close();
    return true;
  } catch (error) {
    if (await failedWith(error, "InvalidPassword")) {
      return false;
    }
    throw error;
  }
}

/** Why `cipher` does not take `password`, as text; null if it does, or if there is none. */
export async function refusalOf(cipher: Strength, password: string): Promise<string | null> {
  if (password === "") {
    return null;
  }
  const { length } = new TextEncoder().encode(password.normalize("NFKC"));
  if (cipher === "Aes256" && length > LONGEST.Aes256) {
    return "This password is too long";
  }
  if (await takes(cipher, password)) {
    // Each character is one byte there.
    return cipher === "Aes128" && password.length > LONGEST.Aes128
      ? `Older readers take at most ${LONGEST.Aes128} characters`
      : null;
  }
  // Some are left out alone, and some cannot be beside others.
  const refused = await refusedOf(
    password,
    async (character) => (await takes(cipher, character)) || (await takes(cipher, `${character}a`)),
  );
  if (refused.length === 0) {
    return "A password cannot mix scripts written left to right and right to left";
  }
  return cipher === "Aes128"
    ? `Older readers do not take ${named(refused)}`
    : `A password cannot have ${named(refused)}`;
}

/** What takes the place of each of `files`, protected. */
export async function protect(
  job: Job,
  files: readonly DeskFile[],
  { cipher, denied, owner, user }: Protection,
): Promise<{ readonly failed: readonly Failure[]; readonly made: ReadonlyMap<DeskFile, DeskFile> }> {
  // It may have been typed too fast for its field to say so.
  const why = (await refusalOf(cipher, user)) ?? (await refusalOf(cipher, owner));
  if (why !== null) {
    throw new Error(why);
  }
  if (owner !== "" && user !== "" && (await isSame(cipher, user, owner))) {
    throw new Error(SAME);
  }
  const made = new Map<DeskFile, DeskFile>();
  const failed = await eachFile(files, async (file, index) => {
    job.step(index, files.length);
    const blob = await build(file, job, {
      cipher,
      restrictions: denied,
      ...(owner !== "" && { ownerPassword: owner }),
      ...(user !== "" && { userPassword: user }),
    });
    made.set(file, await remade(file, blob, null, user === "" ? null : user));
  });
  return { failed, made };
}
