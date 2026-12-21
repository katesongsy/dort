# Manage dotfiles

A mapping tells Dort where the source file lives and where you want to use it. For example, `files/editorrc` is a source inside your repository. `~/.editorrc` is the destination in your home folder. When the file is **Linked**, opening `~/.editorrc` reads the repository file.

## Start with a file in your home folder

Use **Adopt** to bring an existing regular file into your repository. Keep credentials out of ordinary mappings. Use [Secrets](secrets.md) for private material.

1. Open **Files**, then **Discover**. Select an eligible file and choose **Adopt**. If Discover doesn't list the file, use **Manual adopt** in **F2 More** and enter its path.
2. Check the paths in the draft, then choose **Review read-only preview**. Read the source copy, mapping, and link replacement. Choose **Full effects** (`F3`) if offered and use `End` if the footer says **End Read**.
3. Approve when **Adopt all** appears. Dort copies the file, saves the mapping, and links the destination immediately. Check for **Linked** in **Managed**. For a complete example with an existing config file, see [Manage your first file](first-dotfile.md).

## Start with a file already in the repository

1. In **Files**, open **Managed** and choose **Add file mapping** (`n`). Press `Tab` to edit the fields. Give the mapping an ID such as `editor`. Enter `files/editorrc` as **Repository source** and `~/.editorrc` as **Home destination**. Blank profiles use `base`.
2. Choose **Review changes**. Approve **Save manifest change**. This saves the mapping and leaves the home path alone. Choose **Done** to return to **Managed**.
3. Choose **Apply** (`a`) in **Managed**. Without marks it reviews only the selected mapping; on **Overview**, `a` reviews all active links. To review a set, mark mappings with `Space` and press `a` again. Read the effects and approve **Confirm changes**. If a destination name looks sensitive, confirm its mapping ID in the review first. Choose **Done**. Check that the file says **Linked**.

If Dort reports a conflict at the destination, read the reason in the file's details. Keep any unexpected file until you've decided what to do with it. See [common blockers](safety.md#common-blockers).

## Edit or stop managing a file

- To change a live file's contents, edit the repository source. Live links use those edits immediately. To keep a link at an approved commit instead, see [Update pinned files from Git](sync.md).
- To change its profiles or required tools, select the row in **Managed** and choose **Edit file mapping**. Saving changes the mapping only. To change a live link's source or destination, unmanage it first. Move the local copy if needed, then adopt it with the new paths.
- To stop managing a link, select it in **Managed** and choose **Unmanage** (`u`). With marks present, `u` applies to all marked mappings. Dort restores a regular local copy, even if the link was already deleted.
- To remove the local file too, choose **Delete file** (`d`). If the destination was already deleted, it stays absent. Both actions remove the mapping and delete the repository source unless another mapping uses it.

If another file replaced the managed link, the review shows what Dort expected and what is there now. Choose **View diff** to compare readable text before deciding. For **Unmanage**, choose **Keep local copy** to preserve that file or **Use source copy** to back it up and restore repository contents. If another link replaced it, Dort can restore the source copy without changing the other link's target.

The comparison shows one changed section in UTF-8 files up to 64 KiB each. Sensitive files and unsafe paths show a reason instead. For marked files, a copy choice applies to the whole selection.

For **Delete file**, read the warning before approving removal of the unexpected file or link. Dort backs it up first. Cancel to leave everything unchanged. Move a directory or special file aside first. If the repository source is missing, restore it before choosing **Use source copy**.

Dort checks other mappings, including inactive profiles, before removing repository sources. If a local path cannot be checked, correct that path and review again.

## Move links between repositories

Use these workflows when an older repository and a newer one list the same Home paths. Both review before writing, keep the repository files, manifest and registration in place, and can be undone from **Recovery**.

- **Unmanage an old repository.** Select the old repository in **Overview**, open **F2 More**, and choose **Unmanage repository**. Review every installed link, including inactive profiles, and any skipped entries with reasons. Dort copies the bytes currently in use to regular Home files. For a pinned link this is the retained pinned version, not newer checkout bytes. Only pins replaced by the copied links are released.
- **Take over links while applying.** Open **Files / Managed** for the new repository and choose **Apply**, or mark mappings with `Space` and choose **Apply marked** (`a`). When links from another repository block Apply, the review lists them under **Needs attention**. Choose **Review force take over and apply** (`l`) to open a preview without writing files. Check each previous and proposed link, whether contents match, differ, or cannot be compared, the exact pins released, and any remaining file changes. Press `y` to take over the links, then apply the remaining files. **Esc** cancels without changes. Files does not offer takeover outside Apply.

Approval is separate from review. Read to the end, press `y` to write, or `Esc` to cancel with nothing changed.
