<script lang="ts">
import {
  Menu,
  MenuContent,
  type MenuController,
  MenuGroupLabel,
  MenuItem,
  MenuItemIndicator,
  MenuRadioGroup,
  MenuRadioItem,
  MenuSeparator,
  MenuTrigger,
} from "@ui-sdk/svelte/menu";
import Icon from "../parts/Icon.svelte";
import MenuAction from "../parts/MenuAction.svelte";
import SubMenu from "../parts/SubMenu.svelte";
import Tip from "../parts/Tip.svelte";
import { desk } from "./desk.svelte.ts";
import type { DeskFile } from "./file.ts";
import { stillThere } from "./focus.ts";
import type { Paper } from "./place.ts";

interface Props {
  file: DeskFile;
  /** As many rows as show every page. */
  most: number;
  menu: MenuController;
  onRename: () => void;
  onRows: (rows: number) => void;
  rows: number;
}

const PAPERS: readonly { readonly label: string; readonly value: Paper }[] = [
  { label: "As large as the image", value: "fit" },
  { label: "A4", value: "a4" },
  { label: "Letter", value: "letter" },
];

const { file, menu, most, onRename, onRows, rows }: Props = $props();
let key: HTMLElement | undefined;
/** The file it was appended to. */
let into: string | undefined;

const at = $derived(desk.files.indexOf(file));
const refusal = $derived(desk.refusal(file));
const others = $derived(desk.open.filter((other) => other !== file));
const images = $derived(file.pages.filter(({ source }) => source.kind === "image"));
const papers = $derived(new Set(images.map(({ paper }) => paper)));
</script>

<Menu controller={menu} presentation="auto">
  <Tip label={`More for ${file.name}`}>
    {#snippet trigger(props)}
      <MenuTrigger
        {...props}
        class="tray-menu"
        controller={menu}
        {@attach (element: HTMLElement) => {
          key = element;
        }}
      >
        <Icon name="more" />
      </MenuTrigger>
    {/snippet}
  </Tip>
  <MenuContent align="end" finalFocus={() => stillThere(key, into)}>
    <MenuAction icon="text" label="Rename" onSelect={onRename} />
    <MenuAction
      icon="download"
      label="Download"
      onSelect={async () => desk.download([file])}
      why={refusal ?? desk.busy}
    />
    <MenuSeparator />
    <MenuAction
      icon="spread"
      label={most > 1 && rows >= most ? "Show one row" : "Show all pages"}
      onSelect={() => onRows(rows < most ? most : 1)}
      why={most === 1 ? "All pages show" : null}
    />
    <MenuAction icon="duplicate" label="Duplicate" onSelect={() => desk.duplicateFile(file)} why={refusal} />
    <MenuAction
      icon="up"
      label="Move up"
      onSelect={() => desk.moveFile(file.id, desk.files[at - 1]?.id ?? null)}
      why={at === 0 ? "Already first" : null}
    />
    <MenuAction
      icon="down"
      label="Move down"
      onSelect={() => desk.moveFile(file.id, desk.files[at + 2]?.id ?? null)}
      why={at === desk.files.length - 1 ? "Already last" : null}
    />
    <SubMenu icon="merge" label="Append to…" why={refusal ?? (others.length === 0 ? "Needs another file" : null)}>
      {#each others as { id, name } (id)}
        <MenuItem
          value={id}
          onSelect={() => {
            into = id;
            desk.append(file.id, id);
          }}
        >
          {name}
        </MenuItem>
      {/each}
    </SubMenu>
    {#if images.length > 0}
      <MenuSeparator />
      <MenuRadioGroup
        value={papers.size === 1 ? (images[0]?.paper ?? "") : ""}
        onValueChange={(value) => {
          const paper = PAPERS.find((known) => known.value === value);
          if (paper) {
            desk.setPaper(file, paper.value);
          }
        }}
      >
        <MenuGroupLabel>Size of image pages</MenuGroupLabel>
        {#each PAPERS as { label, value } (value)}
          <MenuRadioItem {value} disabled={refusal !== null}>
            <MenuItemIndicator><Icon name="check" /></MenuItemIndicator>
            <span class="item-label">{label}</span>
          </MenuRadioItem>
        {/each}
      </MenuRadioGroup>
    {/if}
    <MenuSeparator />
    <MenuAction icon="delete" label="Remove" onSelect={() => desk.removeFile(file)} />
  </MenuContent>
</Menu>
