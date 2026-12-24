import type { Optimization, SaveOptions } from "starlightpdf";
import { problemOf } from "../../parts/resolution.ts";

export const OPTIMIZATIONS: readonly { readonly label: string; readonly value: Optimization }[] = [
  { label: "Drop unused letters from fonts", value: "SubsetFonts" },
  { label: "Store repeated parts once", value: "Deduplicate" },
  { label: "Compress text and drawings", value: "CompressStreams" },
  { label: "Pack the file's structure", value: "ObjectStreams" },
];

/** What is done to images. */
interface Images {
  /** 1 to 100; null to not compress them again. */
  readonly quality: number | null;
  /** What they are reduced to in pixels per inch; null for none. */
  readonly resolution: number | null;
}

interface Preset {
  readonly about: string;
  /** Null for what the panel is set to. */
  readonly images: Images | null;
  readonly label: string;
}

export const PRESETS = {
  smaller: {
    about: "Images at 100 DPI, more compressed: for screens and email.",
    images: { quality: 50, resolution: 100 },
    label: "Smaller",
  },
  balanced: {
    about: "Images at 200 DPI, a little compressed: for screens and most printers.",
    images: { quality: 75, resolution: 200 },
    label: "Balanced",
  },
  keep: {
    about: "Nothing looks different: the file is only packed better.",
    images: { quality: null, resolution: null },
    label: "Keep images",
  },
  custom: { about: "You choose what is done.", images: null, label: "Custom" },
} as const satisfies Readonly<Record<string, Preset>>;

export type PresetId = keyof typeof PRESETS;

export interface Settings {
  /** The values of the `OPTIMIZATIONS` to do, for `custom`. */
  chosen: readonly string[];
  /** Whether images are reduced to `resolution`, for `custom`. */
  downsample: boolean;
  grayscale: boolean;
  preset: PresetId;
  /** Of images, 1 to 100, for `custom`. */
  quality: number;
  /** Whether images are compressed again, for `custom`. */
  recompress: boolean;
  /** In pixels per inch; maybe one that `problemOf` refuses while typed. */
  resolution: number | null;
}

/** Whether `settings` has a value that is not right. */
export function isWrong({ downsample, preset, resolution }: Settings): boolean {
  return preset === "custom" && downsample && problemOf(resolution) !== undefined;
}

export function optionsOf(settings: Settings): SaveOptions {
  const { quality, resolution } = PRESETS[settings.preset].images ?? {
    quality: settings.recompress ? settings.quality : null,
    resolution: settings.downsample ? settings.resolution : null,
  };
  return {
    optimizations: OPTIMIZATIONS.map(({ value }) => value).filter(
      (value) => settings.preset !== "custom" || settings.chosen.includes(value),
    ),
    ...(quality !== null && { imageQuality: quality }),
    ...(resolution !== null && { imageResolution: resolution }),
    ...(settings.grayscale && { colorSpace: "Gray" as const }),
  };
}
