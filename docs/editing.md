# Editing and recovery

The shortcuts below use the default keymap. Open **Settings › Keymap** to
look up or change a binding.

## Edit several matches

Place the caret in a word and press **Alt+J** to select it. Press **Alt+J**
again to add the next match or **Ctrl+Alt+Shift+J** to select all matches.
**Alt+Shift+J** removes the last selection. To work on adjacent lines, use
**Edit › Add Caret Above** or **Add Caret Below**. Type to edit all selections.

## Live templates

Press **Ctrl+J** to browse the templates available in the active file.
You can also type a template abbreviation and press **Tab**. If completion
is open, dismiss it with **Escape** first. Try `sout` in a Python or Rust
file, or `log` in TypeScript.

Select a block of text and choose **Tools › Save File as Template** to
create a language-specific abbreviation. Without a selection the template
uses the entire file. Include `$END$` once to position the caret after
insertion. Use up to 64 ASCII letters, digits or underscores for the name.
Custom templates are stored under `templates` in the configuration folder.

## Local History

Choose **File › Local History** to browse previous saved versions of the
current file. **Restore in Editor** replaces the buffer in an undoable edit.
Check the result and save it to write the file.

Intelicraft stores up to 20 previous versions per file when you save a
change. Each previous version must fit within 2 MiB. Snapshots contain plain
text and the file path, including any secrets in the source. They live
outside the project in the local application data directory under
`intelicraft/history`. To stop recording new snapshots, turn off Local
History under **Settings › Editor › General › On Save**. Existing snapshots
remain available. Files renamed or deleted outside the editor do not
carry their history to a new path.

## Resolve a Git merge

1. Open **Commit** and choose **Resolve** on a conflicted file. Save or
   discard unsaved buffer changes first.
2. Compare **Base**, **Ours** and **Theirs**. For each conflict, choose
   **Accept Ours**, **Accept Theirs** or **Accept Both**, or edit the result
   directly. Remove all conflict markers.
3. Choose **Save and Stage**. If the file or conflict changed during review,
   reopen it to work from the latest version.
4. Once all conflicts are resolved, use **Commit Staged Merge**. Review the
   complete staged list, including any unrelated staged files, before
   confirming the commit.

The merge editor handles regular UTF-8 text files up to 2 MiB. For binary
files, symbolic links or a resolution that deletes a file, resolve and
stage the path in Git, then refresh **Commit**.
