# TUI navigation and controls

Use this page when you need a particular keyboard action, rather than memorizing the full interface. Start Dort with `dort` or `dort tui`. The bottom action strip and F1 help reflect the currently available actions. If validation feedback is shortened to fit the screen, F1 shows the complete diagnostic in a scrollable reader.

## Interactive interface

Run `dort` or `dort tui`.

- `F1`: Help.
- `Ctrl-P`: Choose a repository. On Overview, `p` also chooses a repository. `Ctrl-T`: Open its profiles. You can also click the scope in the header. Leave a review before switching.
- `F2`: More actions, including contextual commands and About. Choose a row or press a unique displayed shortcut.
- `F8`: Sections (also click it on compact terminals). Overview `o`, Files `f`, Tools `t`, Scripts `k`, History `h`, Manifest `z`, Git `g`. Press `F5` to refresh the current page.
- `r`: review a run in Scripts / Declared. The legacy recovery shortcut still opens Interruptions elsewhere; prefer `h`, then `3`.
- `Enter`: open the selected item or invoke the primary action.
- `Esc`: back.
- `q` / `Ctrl-C`: quit. Active work finishes first.

Forms open with their first editable field focused. Tab and Shift-Tab move between fields; Space opens a focused choice. Enter reviews a draft, while Ctrl-S reviews a multiline editor without inserting a line. Esc goes back; Dort asks before discarding changes, or explicitly retains transferable adoption and repository-scoped declaration drafts.

Use Up and Down to move through lists. Wide lists show details for the selected row on the right. Press `Enter` to read the details, `Tab` to move focus, and `Esc` to go back. `F3` also opens details in Ignored paths, the repository picker and the standalone profile picker.
`Ctrl-F` and `Ctrl-B` work like `PgDn` and `PgUp` to scroll or move the selection in the active view. They do not page while a filter, single-line field, secret field, or operation ID field has focus. Use `/` where a filter is offered.
Named actions start checks, installs or reviews. Numbers switch collection tabs; in fields and filters they are text.

Press `Tab` to enter a form. In a text field, use Left and Right to move the cursor, and Home and End to jump to either end. In a path field, `~` means your home folder when the field accepts a home path. Repository source paths stay relative to the repository.

In the template editor and the manifest repair editor, `Ctrl-F` and `Ctrl-B` page through the text just like `PgDn` and `PgUp`.

Press `Tab` on a partial path to complete it. If several names match, choose one with the arrow keys and Enter. Use Down or `Shift-Tab` to leave a focused path field without completing it. Press `F7` to browse. Enter opens a folder or picks a file, Space uses the current folder, and Left goes up one folder. Esc cancels without changing the field. A chosen path fills the field for you to review.

Reviews show exact effects. Confirm once. Help keeps drafts; choosing another destination drops approval. A window below 48×14 clears approval. If `dort.toml` changes during an Apply review, open a fresh review before approving.

After a failure, choose Done to return and press `F5` to refresh. Approval is never replayed. Open History (`h`), then press `3` to open Interruptions. A blocked earlier operation names its repository and action; open History → Interruptions.

### Overview

Overview summarizes the active profiles, current file observations, last approved tool checks, declared scripts and interrupted work. Values are observations, not guarantees: a stale or unavailable check stays distinct from zero missing packages or zero records. Script history comes from the existing local index, and whether on-change scripts need to run is determined when you review the environment. Press `F5` to refresh the displayed data; opening Overview never runs package managers or scripts.

Choose **Review environment** (`w`, or `3`) to prepare the full setup review, including tools, files and on-change scripts. **Apply active files** (`a`) prepares the narrower file-only review. Use **History → 3 Interruptions** to inspect unresolved work. On an empty repository, select profiles, adopt files or declare tools and scripts before reviewing the environment.

If Yazi is on your PATH when Dort starts, press `y` or choose **Open Yazi** in **F2 More**. Yazi opens the repository folder. Quit Yazi to return to Overview.

### Files
Press `f` to open **1 Managed**. Use `2` for **Discover**, `3` for **Ignored paths**, `4` for **Generated**, and `5` for **Templates**. `g` opens Git. Dort refreshes the managed list after an external edit to `dort.toml` once you close any open draft or review.
- **Managed:** `u` Unmanage restores a local copy and removes the mapping and unused repository source. With marks present, `u` unmanages all marked files. `m` Manual adopt opens an adoption draft. `a` applies the selected mapping, or all marked mappings when marks exist. Apply on Overview reviews all active files. `p` pins the selected link, or all marked links when marks exist. `s` switches the selected pinned link to live, or all marked pinned links when marks exist.
- **Discover:** `a` adopts the selected file, or all marked files when marks exist. `i` Ignore reviews excluding the selected path from discovery. Press `F5` to rescan after changes outside Dort.
- **Ignored paths:** `Enter` opens the details for the selected path. `u` Unignore reviews removing it. The path stays where it is.
- In **Managed**, use **Add file mapping** for a file already in the repository. Select a mapping and use **Edit file mapping** to change its declaration. Review and save before applying. Adoption also lets you choose active profiles.
- In **Managed** and **Discover**, `Space` marks or unmarks. Hidden marks still count. Press `x` to clear marks. Press `=` to expand all tree groups and `-` to collapse all groups. In file lists, `Home` and `End` select the first and last rows. `Delete` clears the display filter.
- **Delete file** (`d`) removes the local destination, mapping, and unused repository source for the selected mapping, or for all marked mappings when marks exist. Review the paths and any changed destination before approving.
#### Generated files

[Work with generated files](commands-generated.md#generated-files) and [repository templates](commands-generated.md#repository-template-files).

## Tools

Open Tools (`t`), then use **1 Declared**, **2 Installed**, **3 History** or **4 Settings**. Settings combines Homebrew and npm. In Declared, press / to filter by tool ID, package, provider or status; Esc leaves the filter and Delete clears it. See [Tool commands](commands-tools.md) for actions.

## Scripts

Open Scripts (`k`):

- **1 Declared:** Add (`a`), Edit (`e`), Remove (`d`), Enter for details, Review run (`r`). Use Space to open a picker or toggle choices, then Enter to accept the selection. F4 switches between Basic and Advanced fields. Add, remove and step through literal arguments with the displayed function keys. The source picker can create a new source without leaving the declaration draft. Review and save the declaration before running. A known blocker offers a corrective action instead of Review run.
- **2 Sources:** New source (`n`), Enter to view, Edit (`e`), Ctrl-S to review saving the source. Track saved sources and inputs with Git.
- **3 History:** Enter for attempt details, / to filter by exact script ID, status and since date, F5 to refresh, F6 to load older matching attempts, Reconcile effects (`u`), Review cleanup (`x`).

Tab moves focus between list and details. Read the review and press `y` to approve a run. Ctrl-C requests cancellation. See [Run setup scripts](scripts.md).


## Profiles

From **Overview**, open **Profiles** with `2`, then choose **New profile**. Enter a name, then press **Space** on each default row to turn it on or off. **All hosts** turns the profile on everywhere; **macOS** and **Linux** turn it on for that platform. Leave all three off for an optional profile. **Edit profile defaults**, **Rename profile**, and **Delete profile** let you pick an existing profile first. Only unused profiles can be deleted. Press **F1 Help** for field details.

In **Overview → Profiles**, select a profile and choose **Local choice**. Select **Use defaults**, **On**, or **Off**, then review and save.

## Environment

Open Overview → Environment (3). Check environment (c) prepares a review of queries; review resume (s) or review abandon (x) is offered on a blocked run when applicable. See [the environment guide](environment.md).

## Secrets

Use Files → Secrets (6) and view Keys (`i`) and Set up key (`n`) for identity setup. The [secret guide](secrets.md) explains import, edit, deploy and key management.

## History and Git

[History and recovery actions](commands-recovery.md) · [Git actions](commands-git.md) · [Tool actions](commands-tools.md)
