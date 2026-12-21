// What the shell shows besides what the backend keeps (`snapshot.view`: the scope and the
// selected Entry): the page in the main area, the detail area's mode, the overlay, Open a Vault,
// and the Entry list's search and sort.
//
// Where later screens plug in (DESIGN.md §7, "One shell"):
// - **Detail area.** `detail` is the mode of the selected Entry's pane: `view` (Vault browser C's
//   tabbed detail), `edit` (Entry editor A, edit in place: Tauri UI 3/7), `history` (Entry
//   history B: 4/7). `editEntry()`, `showHistory()` and `showEntry()` switch it; the pane
//   (`screens/vault-browser/DetailArea.tsx`) renders the screen for the mode.
// - **Pages.** `page` is what fills the main area right of the sidebar: the Vault browser's list
//   and detail, or General / Vault settings C (6/7), Settings → Plugins, Settings → Agent
//   hosts and a Vault's Password Health, which replace them and keep the sidebar. `openSettings(section)`, `openVaultSettings(vault)` and `openPlugins()`
//   go there; `showBrowser()` comes back.
// - **Overlays.** `overlay` floats over the shell, one at a time: the command palette A (4/7),
//   confirmations (`delete` for deleting for good), moving Entries or a Group (`move`), an
//   attachment's preview. Add a kind to
//   `Overlay` and render it in `shell/Overlays.tsx`. Browser requests and the lock prompt are
//   separate (`screens/dialogs/RequestDialogs.tsx`): the backend asks for them, and they show
//   over everything. Popovers (generator, menus) anchor to their trigger instead.
// - **Open a Vault.** `openVault` replaces the whole window with Open a Vault B; `new` is its
//   New Vault state (5/7).
// - **Leaving the Entry editor.** While Entry editor A is open it guards leaving it
//   (`guardLeaving`): every action that would close it (the Sidebar, a settings page, Open a
//   Vault, the palette's and the shortcuts' commands) goes through `leave`, which asks before
//   unsaved changes are dropped.

import { createContext, type ReactNode, useContext, useMemo, useReducer, useRef } from "react";

import type { EntryId, EntryKey, GroupId, MergeNotice, PluginOffer, SortOrder, VaultId } from "@/bindings";

export type Page =
  | { kind: "browser" }
  | { kind: "settings"; section?: string }
  | { kind: "vaultSettings"; vault: VaultId; section?: string }
  /** A Vault's Password Health (`screens/health/`). */
  | { kind: "health"; vault: VaultId; section?: string }
  | { kind: "plugins"; section?: string }
  | { kind: "agentHosts"; section?: string };

export type DetailMode = "view" | "edit" | "history";

export interface ConfirmOverlay {
  kind: "confirm";
  title: string;
  description: string;
  confirmLabel: string;
  /** What Cancel says; "Cancel" when not given. */
  cancelLabel?: string;
  danger?: boolean;
  onConfirm: () => void | Promise<void>;
}

export interface AttachmentOverlay {
  kind: "attachment";
  vault: VaultId;
  entry: string;
  index: number;
  name: string;
  /** For an attachment of an earlier version of the Entry: that version's index in its history. */
  version?: number;
}

/** Confirms A's delete dialog, for an Entry or Group that deleting would delete for good
 * (`screens/dialogs/DeleteDialog.tsx`). */
export interface DeleteOverlay {
  kind: "delete";
  vault: VaultId;
  item:
    | { kind: "entry"; entry: EntryId }
    | { kind: "group"; group: GroupId }
    /** Several selected Entries, of any Vaults (`vault` is the first's), `forGood` of which
     * deleting deletes for good. */
    | { kind: "entries"; entries: EntryKey[]; forGood: number };
}

/** Moving Entries, or a Group, into another Group of their Vault: Move to Group… and Move
 * Group… (`screens/dialogs/MoveDialog.tsx`). */
export interface MoveOverlay {
  kind: "move";
  vault: VaultId;
  item: { kind: "entries"; entries: EntryKey[] } | { kind: "group"; group: GroupId };
}

/** Installing a Plugin: what its package asks for, to agree to before anything is installed, or
 * why keefast refuses it (`screens/plugins/InstallDialog.tsx`). */
export type PluginOverlay =
  | { kind: "installPlugin"; offer: PluginOffer }
  | { kind: "pluginRefused"; message: string; detail: string | null };

/** The standalone Password Generator (`screens/password-generator/GeneratorDialog.tsx`). */
export type Overlay = { kind: "palette" } | { kind: "generator" } | ConfirmOverlay | AttachmentOverlay | DeleteOverlay | MoveOverlay | PluginOverlay;

/** Open a Vault's main area: unlocking a Vault file, a New Vault, or General Settings before any Vault is unlocked. */
export type OpenVaultMode = "unlock" | "new" | "settings";

export interface ShellState {
  page: Page;
  detail: DetailMode;
  overlay: Overlay | null;
  /** Open a Vault B over the whole window, when the user asked for it. (With no Vault unlocked
   * it shows anyway.) */
  openVault: OpenVaultMode | null;
  search: string;
  sort: SortOrder;
  /** Whether the sort goes the other way round: Z to A, oldest first. */
  reversed: boolean;
  /** Whether the Entry list is under a heading per Group, or one flat list. */
  grouped: boolean;
  /** The last Merge notice, until dismissed. */
  merge: (MergeNotice & { at: number }) | null;
  /** The Vault the switcher shows while the list shows a tag, a colour or every Vault. */
  lastVault: VaultId | null;
  /** The Group being renamed in the sidebar, as `<vault>:<group>`. */
  renamingGroup: string | null;
}

type Action =
  | { type: "page"; page: Page }
  | { type: "detail"; mode: DetailMode }
  | { type: "overlay"; overlay: Overlay | null }
  | { type: "togglePalette" }
  | { type: "openVault"; mode: OpenVaultMode | null }
  | { type: "search"; search: string }
  | { type: "sort"; sort: SortOrder }
  | { type: "order"; order: Partial<EntryListOrder> }
  | { type: "merge"; merge: ShellState["merge"] }
  | { type: "lastVault"; vault: VaultId }
  | { type: "renameGroup"; group: string | null };

const initial: ShellState = {
  page: { kind: "browser" },
  detail: "view",
  overlay: null,
  openVault: null,
  search: "",
  sort: "title",
  reversed: false,
  grouped: true,
  merge: null,
  lastVault: null,
  renamingGroup: null,
};

export function shellReducer(state: ShellState, action: Action): ShellState {
  switch (action.type) {
    case "page":
      return { ...state, page: action.page, detail: "view", openVault: null };
    case "detail":
      return { ...state, detail: action.mode, page: { kind: "browser" } };
    case "overlay":
      return { ...state, overlay: action.overlay };
    case "togglePalette":
      return { ...state, overlay: state.overlay?.kind === "palette" ? null : { kind: "palette" } };
    case "openVault":
      return { ...state, openVault: action.mode, overlay: null };
    case "search":
      return { ...state, search: action.search };
    case "sort":
      return { ...state, sort: action.sort };
    case "order":
      return { ...state, ...action.order };
    case "merge":
      return { ...state, merge: action.merge };
    case "lastVault":
      return state.lastVault === action.vault ? state : { ...state, lastVault: action.vault };
    case "renameGroup":
      return { ...state, renamingGroup: action.group };
  }
}

export interface ShellActions {
  showBrowser(): void;
  openSettings(section?: string): void;
  openVaultSettings(vault: VaultId, section?: string): void;
  /** The Vault's Password Health, at one of its sections (`reused`, `weak`…) if given. */
  openHealth(vault: VaultId, section?: string): void;
  openPlugins(section?: string): void;
  openAgentHosts(section?: string): void;
  /** Back to the selected Entry's detail from editing or its history. */
  showEntry(): void;
  editEntry(): void;
  showHistory(): void;
  openOverlay(overlay: Overlay): void;
  closeOverlay(): void;
  togglePalette(): void;
  confirm(options: Omit<ConfirmOverlay, "kind">): void;
  showOpenVault(mode?: OpenVaultMode): void;
  closeOpenVault(): void;
  setSearch(search: string): void;
  setSort(sort: SortOrder): void;
  /** Changes how the Entry list is ordered: by what, which way round, under Group headings or
   * not. */
  setOrder(order: Partial<EntryListOrder>): void;
  showMerge(notice: MergeNotice): void;
  dismissMerge(): void;
  rememberVault(vault: VaultId): void;
  /** Starts renaming a Group in the sidebar (`<vault>:<group>`), or stops. */
  renameGroup(group: string | null): void;
  /** Runs `proceed`, which takes the user away from what they are editing, once the Entry
   * editor's guard lets it: at once when nothing is unsaved, after asking otherwise. */
  leave(proceed: () => void): void;
  /** Sets the guard `leave` asks while the Entry editor is open, and clears it with `null`. */
  guardLeaving(guard: LeaveGuard | null): void;
}

/** How the Entry list is ordered. */
export interface EntryListOrder {
  sort: SortOrder;
  reversed: boolean;
  grouped: boolean;
}

/** Runs `proceed` when leaving may drop nothing, or once the user agrees to drop it. */
export type LeaveGuard = (proceed: () => void) => void;

const ShellContext = createContext<{ state: ShellState; actions: ShellActions } | null>(null);

export function ShellProvider({ children, initialState }: { children: ReactNode; initialState?: Partial<ShellState> }) {
  const [state, dispatch] = useReducer(shellReducer, { ...initial, ...initialState });
  const guard = useRef<LeaveGuard | null>(null);
  const actions = useMemo<ShellActions>(() => {
    const leave = (proceed: () => void) => (guard.current ? guard.current(proceed) : proceed());
    /** A page replaces the Entry editor, so going to one asks first. */
    const page = (page: Page) => leave(() => dispatch({ type: "page", page }));
    return {
      showBrowser: () => page({ kind: "browser" }),
      openSettings: (section) => page({ kind: "settings", section }),
      openVaultSettings: (vault, section) => page({ kind: "vaultSettings", vault, section }),
      openHealth: (vault, section) => page({ kind: "health", vault, section }),
      openPlugins: (section) => page({ kind: "plugins", section }),
      openAgentHosts: (section) => page({ kind: "agentHosts", section }),
      showEntry: () => dispatch({ type: "detail", mode: "view" }),
      editEntry: () => dispatch({ type: "detail", mode: "edit" }),
      showHistory: () => dispatch({ type: "detail", mode: "history" }),
      openOverlay: (overlay) => dispatch({ type: "overlay", overlay }),
      closeOverlay: () => dispatch({ type: "overlay", overlay: null }),
      togglePalette: () => dispatch({ type: "togglePalette" }),
      confirm: (options) => dispatch({ type: "overlay", overlay: { kind: "confirm", ...options } }),
      // Open a Vault replaces the whole window, the Entry editor with it.
      showOpenVault: (mode = "unlock") => leave(() => dispatch({ type: "openVault", mode })),
      closeOpenVault: () => dispatch({ type: "openVault", mode: null }),
      setSearch: (search) => dispatch({ type: "search", search }),
      setSort: (sort) => dispatch({ type: "sort", sort }),
      setOrder: (order) => dispatch({ type: "order", order }),
      showMerge: (notice) => dispatch({ type: "merge", merge: { ...notice, at: Date.now() } }),
      dismissMerge: () => dispatch({ type: "merge", merge: null }),
      rememberVault: (vault) => dispatch({ type: "lastVault", vault }),
      renameGroup: (group) => dispatch({ type: "renameGroup", group }),
      leave,
      guardLeaving: (next) => {
        guard.current = next;
      },
    };
  }, []);
  const value = useMemo(() => ({ state, actions }), [state, actions]);
  return <ShellContext.Provider value={value}>{children}</ShellContext.Provider>;
}

export function useShell() {
  const shell = useContext(ShellContext);
  if (!shell) throw new Error("useShell outside ShellProvider");
  return shell;
}
