import appWindow from "@phosphor-icons/core/regular/app-window.svg?raw";
import arrowClockwise from "@phosphor-icons/core/regular/arrow-clockwise.svg?raw";
import arrowCounterClockwise from "@phosphor-icons/core/regular/arrow-counter-clockwise.svg?raw";
import arrowDown from "@phosphor-icons/core/regular/arrow-down.svg?raw";
import arrowLeft from "@phosphor-icons/core/regular/arrow-left.svg?raw";
import arrowRight from "@phosphor-icons/core/regular/arrow-right.svg?raw";
import arrowUUpLeft from "@phosphor-icons/core/regular/arrow-u-up-left.svg?raw";
import arrowUUpRight from "@phosphor-icons/core/regular/arrow-u-up-right.svg?raw";
import arrowUp from "@phosphor-icons/core/regular/arrow-up.svg?raw";
import arrowsHorizontal from "@phosphor-icons/core/regular/arrows-horizontal.svg?raw";
import arrowsInLineVertical from "@phosphor-icons/core/regular/arrows-in-line-vertical.svg?raw";
import arrowsLeftRight from "@phosphor-icons/core/regular/arrows-left-right.svg?raw";
import arrowsMerge from "@phosphor-icons/core/regular/arrows-merge.svg?raw";
import caretDown from "@phosphor-icons/core/regular/caret-down.svg?raw";
import chatText from "@phosphor-icons/core/regular/chat-text.svg?raw";
import check from "@phosphor-icons/core/regular/check.svg?raw";
import clipboard from "@phosphor-icons/core/regular/clipboard.svg?raw";
import copy from "@phosphor-icons/core/regular/copy.svg?raw";
import copySimple from "@phosphor-icons/core/regular/copy-simple.svg?raw";
import cornersOut from "@phosphor-icons/core/regular/corners-out.svg?raw";
import crop from "@phosphor-icons/core/regular/crop.svg?raw";
import cursorText from "@phosphor-icons/core/regular/cursor-text.svg?raw";
import dotsSixVertical from "@phosphor-icons/core/regular/dots-six-vertical.svg?raw";
import dotsThree from "@phosphor-icons/core/regular/dots-three.svg?raw";
import downloadSimple from "@phosphor-icons/core/regular/download-simple.svg?raw";
import eraser from "@phosphor-icons/core/regular/eraser.svg?raw";
import exportIcon from "@phosphor-icons/core/regular/export.svg?raw";
import eye from "@phosphor-icons/core/regular/eye.svg?raw";
import fileImage from "@phosphor-icons/core/regular/file-image.svg?raw";
import filePlus from "@phosphor-icons/core/regular/file-plus.svg?raw";
import folderSimplePlus from "@phosphor-icons/core/regular/folder-simple-plus.svg?raw";
import gridFour from "@phosphor-icons/core/regular/grid-four.svg?raw";
import handPalm from "@phosphor-icons/core/regular/hand-palm.svg?raw";
import hardDrive from "@phosphor-icons/core/regular/hard-drive.svg?raw";
import hash from "@phosphor-icons/core/regular/hash.svg?raw";
import highlighter from "@phosphor-icons/core/regular/highlighter.svg?raw";
import hourglass from "@phosphor-icons/core/regular/hourglass.svg?raw";
import image from "@phosphor-icons/core/regular/image.svg?raw";
import keyboard from "@phosphor-icons/core/regular/keyboard.svg?raw";
import linkSimple from "@phosphor-icons/core/regular/link-simple.svg?raw";
import listBullets from "@phosphor-icons/core/regular/list-bullets.svg?raw";
import lock from "@phosphor-icons/core/regular/lock.svg?raw";
import lockOpen from "@phosphor-icons/core/regular/lock-open.svg?raw";
import magnifyingGlass from "@phosphor-icons/core/regular/magnifying-glass.svg?raw";
import magnifyingGlassMinus from "@phosphor-icons/core/regular/magnifying-glass-minus.svg?raw";
import magnifyingGlassPlus from "@phosphor-icons/core/regular/magnifying-glass-plus.svg?raw";
import minus from "@phosphor-icons/core/regular/minus.svg?raw";
import plus from "@phosphor-icons/core/regular/plus.svg?raw";
import pushPin from "@phosphor-icons/core/regular/push-pin.svg?raw";
import pushPinSlash from "@phosphor-icons/core/regular/push-pin-slash.svg?raw";
import resize from "@phosphor-icons/core/regular/resize.svg?raw";
import scan from "@phosphor-icons/core/regular/scan.svg?raw";
import scissors from "@phosphor-icons/core/regular/scissors.svg?raw";
import scribbleLoop from "@phosphor-icons/core/regular/scribble-loop.svg?raw";
import signature from "@phosphor-icons/core/regular/signature.svg?raw";
import squaresFour from "@phosphor-icons/core/regular/squares-four.svg?raw";
import stamp from "@phosphor-icons/core/regular/stamp.svg?raw";
import tag from "@phosphor-icons/core/regular/tag.svg?raw";
import textT from "@phosphor-icons/core/regular/text-t.svg?raw";
import textbox from "@phosphor-icons/core/regular/textbox.svg?raw";
import trash from "@phosphor-icons/core/regular/trash.svg?raw";
import warning from "@phosphor-icons/core/regular/warning.svg?raw";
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
  copy: copySimple,
  crop,
  cut: scissors,
  delete: trash,
  device: hardDrive,
  down: arrowDown,
  download: downloadSimple,
  draw: scribbleLoop,
  duplicate: copy,
  "edit-text": cursorText,
  edits: listBullets,
  extract: exportIcon,
  eye,
  fields: textbox,
  find: magnifyingGlass,
  "fit-page": cornersOut,
  "fit-width": arrowsHorizontal,
  forms: signature,
  grip: dotsSixVertical,
  hand: handPalm,
  highlight: highlighter,
  image,
  install: appWindow,
  keyboard,
  later: arrowRight,
  link: linkSimple,
  lock,
  merge: arrowsMerge,
  metadata: tag,
  minus,
  more: dotsThree,
  move: folderSimplePlus,
  "page-numbers": hash,
  paste: clipboard,
  pin: pushPin,
  planned: hourglass,
  previous: arrowLeft,
  redact: eraser,
  repair: wrench,
  resize,
  "rotate-left": arrowCounterClockwise,
  "rotate-right": arrowClockwise,
  scan,
  sheets: gridFour,
  signatures: signature,
  split: scissors,
  spread: squaresFour,
  text: textT,
  "to-images": fileImage,
  unlock: lockOpen,
  undo: arrowUUpLeft,
  redo: arrowUUpRight,
  unpin: pushPinSlash,
  up: arrowUp,
  warning,
  watermark: stamp,
  "zoom-in": magnifyingGlassPlus,
  "zoom-out": magnifyingGlassMinus,
} as const;

export type IconName = keyof typeof ICONS;
