<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Checkbox, CheckboxIndicator } from "@ui-sdk/svelte/checkbox";
import { formatFileSize } from "@ui-sdk/svelte/file-input";
import { createMenuController, MenuContextTrigger } from "@ui-sdk/svelte/menu";
import {
  ScrollArea,
  ScrollAreaContent,
  ScrollAreaScrollbar,
  ScrollAreaThumb,
  ScrollAreaViewport,
} from "@ui-sdk/svelte/scroll-area";
import { tick } from "svelte";
import { baseName } from "../library.ts";
import Icon from "../parts/Icon.svelte";
import { pickFiles } from "../parts/picker.ts";
import Tip from "../parts/Tip.svelte";
import { desk } from "./desk.svelte.ts";
import { bytesOf, type DeskFile } from "./file.ts";
import { focusPage } from "./focus.ts";
import Marks from "./Marks.svelte";
import { counted } from "./names.ts";
import Page from "./Page.svelte";
import { pageMenu } from "./page-menu.ts";
import { Rename, RenameInput, RenameTrigger } from "./rename.ts";
import { RowsEdge } from "./rows.ts";
import { StripsGrip, StripsStrip, StripsTray } from "./strips.ts";
import TrayMenu from "./TrayMenu.svelte";

const { file }: { file: DeskFile } = $props();
const uid = $props.id();
const menu = createMenuController();

/** How near a page's side the pointer is at the gap there, in pixels. */
const BESIDE = 24;
/** What pixels may be off by once widths are rounded. */
const ROUNDING = 0.5;

/** How many rows of pages it shows while the user drags its edge. */
let pulled: number | null = $state(null);
/** What the pages need to be all there: so many rows, each so high. */
let need: { readonly height: number; readonly rows: number } = $state.raw({ height: 1, rows: 1 });
/** The page after the gap that the scissors are in, and where it is in the strip. */
let gap: { readonly height: number; readonly page: string; readonly x: number; readonly y: number } | null =
  $state.raw(null);
/** The page focused last in the strip; the scissors rest beside it. */
let focused: HTMLElement | null = null;

const bytes = $derived(bytesOf(file));
const why = $derived(desk.whyShut(file));
const refusal = $derived(desk.refusal(file));
const rows = $derived(desk.rows.get(file.id) ?? 1);
const chosen = $derived(file.pages.filter(({ id }) => desk.selection.has(id)).length);
const shown = $derived(Math.min(pulled ?? rows, need.rows));
const cutAt = $derived(file.pages.findIndex(({ id }) => id === gap?.page));

function showGap(page: Element | null | undefined): void {
  gap =
    page instanceof HTMLElement && page.dataset["page"] !== undefined
      ? { height: page.offsetHeight, page: page.dataset["page"], x: page.offsetLeft, y: page.offsetTop }
      : null;
}

/** Shows the gap beside the page focused last: before it, or after the first. */
function rest(): void {
  showGap(focused?.previousElementSibling ? focused : focused?.nextElementSibling);
}

/** The rows that `pages` take in `strip`, whether they wrap now or not. */
function measure(pages: HTMLElement, strip: HTMLElement): void {
  const { columnGap, paddingInlineStart } = getComputedStyle(pages);
  const { paddingInline } = getComputedStyle(pages.parentElement ?? pages);
  const [before = 0, after = before] = paddingInline.split(" ").map(Number.parseFloat);
  const room = strip.clientWidth - before - after - Number.parseFloat(paddingInlineStart);
  const space = Number.parseFloat(columnGap);
  let [count, end] = [1, -space];
  let height = 1;
  for (const page of pages.children) {
    const box = page.getBoundingClientRect();
    end += space + box.width;
    if (end > room + ROUNDING && end > box.width) {
      count += 1;
      end = box.width;
    }
    height = Math.max(height, box.height);
  }
  if (need.rows !== count || need.height !== height) {
    need = { height, rows: count };
  }
}

/** Measures `pages`, and finds the gap again, whenever they are laid out anew. */
function relocate(pages: HTMLElement): () => void {
  const strip = pages.closest<HTMLElement>(".strip") ?? pages;
  const observer = new ResizeObserver(() => {
    measure(pages, strip);
    if (gap) {
      showGap(pages.querySelector(`[data-page="${gap.page}"]`));
    }
  });
  observer.observe(pages);
  observer.observe(strip);
  return () => observer.disconnect();
}

/** The page of `pages` that the gap at the pointer is before. */
function afterGap(pages: Element, { clientX, clientY }: PointerEvent): Element | undefined {
  return [...pages.children].find((page) => {
    const { bottom, left, top } = page.getBoundingClientRect();
    return clientY >= top && clientY <= bottom && clientX < left && left - clientX <= BESIDE;
  });
}

function follow(event: PointerEvent): void {
  const { clientX, pointerType, target } = event;
  if (!(target instanceof Element) || pointerType === "touch" || why !== null) {
    return;
  }
  const page = target.closest("[data-page]");
  if (page === null) {
    const next = target.matches(".pages") ? afterGap(target, event) : undefined;
    if (next) {
      showGap(next);
    }
    return;
  }
  const { left, right } = page.getBoundingClientRect();
  if (clientX - left < BESIDE) {
    showGap(page);
  } else if (right - clientX < BESIDE) {
    showGap(page.nextElementSibling);
  } else {
    rest();
  }
}

function enter({ target }: FocusEvent): void {
  const page = target instanceof Element ? target.closest<HTMLElement>("[data-page]") : null;
  if (page && why === null) {
    focused = page;
    rest();
  }
}

function leave({ currentTarget, relatedTarget }: FocusEvent): void {
  if (!(currentTarget instanceof Node && relatedTarget instanceof Node && currentTarget.contains(relatedTarget))) {
    focused = null;
    gap = null;
  }
}

/** Has the name typed over, once what was pressed for that is done with the focus. */
function rename(): void {
  setTimeout(() => {
    document.querySelector<HTMLElement>(`[data-file="${file.id}"] [data-slot="rename-trigger"]`)?.click();
  });
}

$effect(() => {
  if (desk.naming === file.id) {
    desk.naming = null;
    rename();
  }
});

async function cut(): Promise<void> {
  if (gap) {
    const { page } = gap;
    gap = null;
    desk.cutBefore(page);
    await tick();
    focusPage(page);
  }
}
</script>

<StripsTray
  value={file.id}
  aria-label={file.name}
  class="tray"
  data-selected={chosen === 0 ? undefined : chosen === file.pages.length ? "all" : "some"}
  data-shut={why ?? undefined}
  data-rows={shown > 1 ? Math.ceil(shown) : undefined}
  onfocusin={enter}
  onfocusout={leave}
  onpointerleave={rest}
  onpointermove={follow}
>
  <MenuContextTrigger controller={menu}>
    {#snippet render({ props: area })}
      <header {...area} class="tray-header">
        <StripsGrip value={file.id} class="tray-grip" title="Drag to move the file"><Icon name="grip" /></StripsGrip>
        <Tip label={`Select ${file.name}`} why={refusal}>
          {#snippet trigger(props)}
            <Checkbox
              {...props}
              aria-disabled={why !== null}
              readOnly={why !== null}
              checked={chosen === file.pages.length || (chosen > 0 && "indeterminate")}
              onCheckedChange={(checked) => desk.selectFile(file, checked === true)}
            >
              <CheckboxIndicator>
                {#snippet children({ indeterminate })}
                  <Icon name={indeterminate ? "minus" : "check"} />
                {/snippet}
              </CheckboxIndicator>
            </Checkbox>
          {/snippet}
        </Tip>
        <h2 class="tray-name">
          <Rename name={baseName(file.name)} commit={(name: string) => desk.rename(file, name)}>
            {#snippet children({ editing }: { editing: boolean })}
              {#if editing}
                <RenameInput
                  aria-label="File name"
                  autocomplete="off"
                  spellcheck={false}
                  oncontextmenu={(event: MouseEvent) => event.stopPropagation()}
                />
              {:else}
                <RenameTrigger aria-label={`Rename ${file.name}`} title={file.name}>{file.name}</RenameTrigger>
              {/if}
            {/snippet}
          </Rename>
        </h2>
        <p class="tray-readout">
          {counted(file.pages.length, "page")}
          {#if bytes !== null}
            <span class="tray-size">
              ·
              {#if file.before !== null}
                {formatFileSize(file.before)}
                →
              {/if}
              {formatFileSize(bytes)}
            </span>
          {/if}
        </p>
        <Marks {file} />
        {#if why !== null}
          <Button
            class="reopen-key"
            aria-describedby={`${uid}-why`}
            aria-label={why === "password" ? `Enter password for ${file.name}` : `Try ${file.name} again`}
            onclick={async () => desk.reopen(file)}
          >
            <Icon name={why === "password" ? "unlock" : "repair"} />
            <span>{why === "password" ? "Enter password" : "Try again"}</span>
          </Button>
          <p id={`${uid}-why`} class="tray-why">
            {why === "password" ? "Locked again: passwords are not remembered." : "It cannot be read any more."}
          </p>
        {/if}
        <div class="tray-keys">
          <Tip label={`Download ${file.name}`} onclick={async () => desk.download([file])} why={refusal ?? desk.busy}>
            <Icon name="download" />
          </Tip>
          <TrayMenu
            {file}
            {menu}
            most={need.rows}
            onRename={rename}
            onRows={(count) => desk.setRows(file, count)}
            rows={shown}
          />
        </div>
      </header>
    {/snippet}
  </MenuContextTrigger>
  <ScrollArea
    class="strip-area"
    type="auto"
    {@attach ({ style }: HTMLElement) => {
      style.setProperty("--rows-height", shown < need.rows ? `${shown * need.height}px` : "auto");
    }}
  >
    <ScrollAreaViewport class="strip">
      <ScrollAreaContent class="strip-content">
        <MenuContextTrigger controller={pageMenu}>
          {#snippet render({ props })}
            <StripsStrip
              {...props}
              value={file.id}
              aria-label={`Pages of ${file.name}`}
              class="pages"
              {@attach relocate}
            >
              {#each file.pages as page, index (page.id)}
                <Page {file} {index} {page} />
              {/each}
            </StripsStrip>
          {/snippet}
        </MenuContextTrigger>
        {#if gap && cutAt > 0}
          <div
            class="page-gap"
            {@attach ({ style }: HTMLElement) => {
              style.setProperty("--x", `${gap?.x}px`);
              style.setProperty("--y", `${gap?.y}px`);
              style.setProperty("--height", `${gap?.height}px`);
            }}
          >
            <Tip class="cut-key" label={`Cut ${file.name} before page ${cutAt + 1}`} onclick={cut}>
              <Icon name="split" />
            </Tip>
          </div>
        {/if}
        <div class="end-slot" data-end>
          <Tip
            label={`Add files to ${file.name}`}
            onclick={() => pickFiles({ before: null, file: file.id })}
            plain
            why={refusal}
          >
            <Icon name="add" />
            <span>Files</span>
          </Tip>
          <Tip label={`Add blank page to ${file.name}`} onclick={() => desk.addBlank(file)} plain why={refusal}>
            <Icon name="blank" />
            <span>Blank page</span>
          </Tip>
        </div>
      </ScrollAreaContent>
    </ScrollAreaViewport>
    {#if shown > 1}
      <ScrollAreaScrollbar orientation="vertical"><ScrollAreaThumb /></ScrollAreaScrollbar>
    {:else}
      <ScrollAreaScrollbar orientation="horizontal"><ScrollAreaThumb /></ScrollAreaScrollbar>
    {/if}
  </ScrollArea>
  {#if need.rows > 1}
    <RowsEdge
      class="tray-resize"
      aria-label={`Rows shown of ${file.name}`}
      max={need.rows}
      onPull={(count: number | null) => {
        pulled = count;
      }}
      onRowsChange={(count: number) => desk.setRows(file, count)}
      rowHeight={need.height}
      rows={Math.min(rows, need.rows)}
    />
  {/if}
</StripsTray>
