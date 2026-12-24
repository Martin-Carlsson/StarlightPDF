// Files of the browser that belong to this site alone: its origin private file system (whatwg/fs).

/** All is in this directory, so that clearing leaves nothing. */
const HOME = "desk";
const DESK = "desk.json";

export interface Store {
  /** Deletes everything. */
  readonly clear: () => Promise<void>;
  /** The bytes kept as `id`, read from the device as needed; null if there are none. */
  readonly get: (id: string) => Promise<File | null>;
  /** Deletes all bytes but those of `ids`. */
  readonly keep: (ids: ReadonlySet<string>) => Promise<void>;
  /** Keeps `blob` as `id`; gives the same bytes, now read from the device. */
  readonly put: (id: string, blob: Blob) => Promise<Blob>;
  /** The text written last; null if there is none. */
  readonly read: () => Promise<string | null>;
  /** Replaces the text once all of it is written; null deletes it. */
  readonly write: (text: string | null) => Promise<void>;
}

function isMissing(error: unknown): boolean {
  return error instanceof DOMException && error.name === "NotFoundError";
}

/** Why `data` could not be written: Chrome may say that it cannot read `data` when there is no room for it. */
async function reasonFor(error: unknown, data: Blob | string): Promise<unknown> {
  if (!(error instanceof DOMException && error.name === "NotReadableError" && data instanceof Blob)) {
    return error;
  }
  return await data
    .slice(0, 1)
    .arrayBuffer()
    .then(
      () => new DOMException("No room left", "QuotaExceededError"),
      () => error,
    );
}

/** What `task` gives, or null if what it needs is not there. */
async function ifThere<T>(task: Promise<T>): Promise<T | null> {
  try {
    return await task;
  } catch (error) {
    if (isMissing(error)) {
      return null;
    }
    throw error;
  }
}

/** What is kept in `root`. */
function storeIn(root: FileSystemDirectoryHandle): Store {
  async function home(): Promise<FileSystemDirectoryHandle | null> {
    return await ifThere(root.getDirectoryHandle(HOME));
  }

  async function get(name: string): Promise<File | null> {
    const directory = await home();
    const handle = directory && (await ifThere(directory.getFileHandle(name)));
    return handle && (await handle.getFile());
  }

  async function remove(name: string): Promise<void> {
    const directory = await home();
    if (directory) {
      await ifThere(directory.removeEntry(name));
    }
  }

  /** What is written takes its place only when closed, so what was there before outlives a failure. */
  async function put(name: string, data: Blob | string): Promise<File> {
    const directory = await root.getDirectoryHandle(HOME, { create: true });
    const known = await get(name);
    const handle = await directory.getFileHandle(name, { create: true });
    try {
      const writable = await handle.createWritable();
      try {
        await writable.write(data);
        await writable.close();
      } catch (error) {
        await writable.abort().catch(() => undefined);
        throw error;
      }
    } catch (error) {
      if (!known) {
        await remove(name).catch(() => undefined);
      }
      throw await reasonFor(error, data);
    }
    return await handle.getFile();
  }

  return {
    clear: async () => {
      await ifThere(root.removeEntry(HOME, { recursive: true }));
    },
    get,
    keep: async (ids) => {
      const names = await Array.fromAsync((await home())?.keys() ?? []);
      for (const name of names) {
        if (name !== DESK && !ids.has(name)) {
          await remove(name);
        }
      }
    },
    put: async (id, blob) => {
      const file = await put(id, blob);
      return file.slice(0, file.size, blob.type);
    },
    read: async () => (await (await get(DESK))?.text()) ?? null,
    write: async (text) => {
      await (text === null ? remove(DESK) : put(DESK, text));
    },
  };
}

/** The store, or null if this browser has none that a page can write to. */
export async function openStore(): Promise<Store | null> {
  if (
    !(
      "storage" in navigator &&
      "locks" in navigator &&
      "getDirectory" in navigator.storage &&
      "createWritable" in FileSystemFileHandle.prototype
    )
  ) {
    return null;
  }
  // Private windows may refuse it.
  const root = await navigator.storage.getDirectory().catch(() => null);
  return root && storeIn(root);
}
