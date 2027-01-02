// Runs `image_frames` cases, and reads the images a form paints.
import {
  IDENTITY,
  entry,
  failed,
  imageValue,
  numbers,
  objectAt,
  painted,
  product,
  resolve,
  rounded,
  shownMatrix,
  streamBytes,
  text,
  xobject,
} from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Document, ImageFrame, ObjectId } from "../api.mts"
 */

/**
 * What `read` gives of each image the form `id` paints, in order, `;`-separated, where `ctm` is in effect at the form's
 * `Do`; its `Matrix` counts into `matrix` (ISO 32000-2:2020, 8.10.1).
 * @type {(api: Api, document: Document, id: ObjectId, read: string, ctm: number[]) => Promise<string>}
 */
export async function form(api, document, id, read, ctm) {
  const dictionary = await objectAt(document, id);
  const subtype = entry(dictionary, "Subtype");
  if (subtype === undefined || !("name" in subtype) || subtype.name !== "Form") {
    throw new Error(`${id.number} ${id.generation} is not a form XObject`);
  }
  const given = entry(dictionary, "Matrix");
  let matrix = IDENTITY;
  if (given !== undefined) {
    const found = await resolve(document, given);
    if (!("array" in found)) {
      throw new Error("Matrix is not an array");
    }
    matrix = numbers(found.array.map(text), 6);
  }
  const content = new TextDecoder("latin1").decode(await streamBytes(api, document, id, true));
  /** @type {string[]} */
  const values = [];
  for (const [label, at] of painted(content, product(matrix, ctm))) {
    values.push(await imageValue(api, document, await xobject(document, dictionary, label), read, shownMatrix(at)));
  }
  return values.join(";");
}

/** `frame` as `WIDTH HEIGHT HORIZONTAL VERTICAL`, a resolution `-` without one. @type {(frame: ImageFrame) => string} */
function shown(frame) {
  const resolutions = [frame.horizontalResolution, frame.verticalResolution];
  return [frame.width, frame.height, ...resolutions.map((value) => (value === null ? "-" : rounded(value)))].join(" ");
}

/**
 * The count, then the frames of the image file the one argument names, each as `shown` gives it, `;`-separated; a
 * failing call's code after the frames read before it.
 * @type {(api: Api, environment: Environment, args: string[], expected: string) => Promise<string>}
 */
export async function frames(api, environment, args, expected) {
  const [path, ...rest] = args;
  if (path === undefined || rest.length > 0) {
    throw new Error("takes one path");
  }
  const found = await api.imageFrames(await api.Source.fromBytes(await environment.bytes(path)));
  const parts = [String(found.count)];
  try {
    for await (const frame of found) {
      parts.push(shown(frame));
    }
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      throw error;
    }
    parts.push(failed(error, expected));
  }
  return parts.join(";");
}
