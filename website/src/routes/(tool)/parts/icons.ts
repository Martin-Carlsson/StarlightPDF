import arrowClockwise from "@phosphor-icons/core/regular/arrow-clockwise.svg?raw";
import arrowCounterClockwise from "@phosphor-icons/core/regular/arrow-counter-clockwise.svg?raw";
import arrowDown from "@phosphor-icons/core/regular/arrow-down.svg?raw";
import arrowLeft from "@phosphor-icons/core/regular/arrow-left.svg?raw";
import arrowLineUp from "@phosphor-icons/core/regular/arrow-line-up.svg?raw";
import arrowRight from "@phosphor-icons/core/regular/arrow-right.svg?raw";
import arrowUp from "@phosphor-icons/core/regular/arrow-up.svg?raw";
import arrowsInLineVertical from "@phosphor-icons/core/regular/arrows-in-line-vertical.svg?raw";
import arrowsLeftRight from "@phosphor-icons/core/regular/arrows-left-right.svg?raw";
import arrowsMerge from "@phosphor-icons/core/regular/arrows-merge.svg?raw";
import caretDown from "@phosphor-icons/core/regular/caret-down.svg?raw";
import chatText from "@phosphor-icons/core/regular/chat-text.svg?raw";
import check from "@phosphor-icons/core/regular/check.svg?raw";
import checkSquare from "@phosphor-icons/core/regular/check-square.svg?raw";
import copy from "@phosphor-icons/core/regular/copy.svg?raw";
import crop from "@phosphor-icons/core/regular/crop.svg?raw";
import downloadSimple from "@phosphor-icons/core/regular/download-simple.svg?raw";
import eraser from "@phosphor-icons/core/regular/eraser.svg?raw";
import exportIcon from "@phosphor-icons/core/regular/export.svg?raw";
import eye from "@phosphor-icons/core/regular/eye.svg?raw";
import fileImage from "@phosphor-icons/core/regular/file-image.svg?raw";
import filePlus from "@phosphor-icons/core/regular/file-plus.svg?raw";
import images from "@phosphor-icons/core/regular/images.svg?raw";
import lock from "@phosphor-icons/core/regular/lock.svg?raw";
import lockOpen from "@phosphor-icons/core/regular/lock-open.svg?raw";
import minus from "@phosphor-icons/core/regular/minus.svg?raw";
import plus from "@phosphor-icons/core/regular/plus.svg?raw";
import scissors from "@phosphor-icons/core/regular/scissors.svg?raw";
import signature from "@phosphor-icons/core/regular/signature.svg?raw";
import squaresFour from "@phosphor-icons/core/regular/squares-four.svg?raw";
import stamp from "@phosphor-icons/core/regular/stamp.svg?raw";
import tag from "@phosphor-icons/core/regular/tag.svg?raw";
import textT from "@phosphor-icons/core/regular/text-t.svg?raw";
import trash from "@phosphor-icons/core/regular/trash.svg?raw";
import wrench from "@phosphor-icons/core/regular/wrench.svg?raw";
import x from "@phosphor-icons/core/regular/x.svg?raw";

/** The icons of parts/Icon.svelte, from Phosphor, regular weight. */
export const ICONS = {
  add: plus,
  annotations: chatText,
  blank: filePlus,
  check,
  chevron: caretDown,
  close: x,
  compress: arrowsInLineVertical,
  convert: arrowsLeftRight,
  crop,
  delete: trash,
  down: arrowDown,
  download: downloadSimple,
  duplicate: copy,
  extract: exportIcon,
  eye,
  forms: signature,
  "from-images": images,
  later: arrowRight,
  lock,
  merge: arrowsMerge,
  metadata: tag,
  minus,
  organize: squaresFour,
  previous: arrowLeft,
  redact: eraser,
  repair: wrench,
  "rotate-left": arrowCounterClockwise,
  "rotate-right": arrowClockwise,
  select: checkSquare,
  split: scissors,
  text: textT,
  "to-images": fileImage,
  unlock: lockOpen,
  up: arrowUp,
  use: arrowLineUp,
  watermark: stamp,
} as const;

export type IconName = keyof typeof ICONS;
