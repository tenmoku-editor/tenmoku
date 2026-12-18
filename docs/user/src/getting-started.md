# Getting started

> Status: stub

How to install Tenmoku, open a folder, and find your way around the window.

## From the command line

`tenmoku` opens files and folders: `tenmoku src/main.rs:12`, `tenmoku .`. A
running Tenmoku takes the launch, so the files open in its windows.

| Option | What it does |
| --- | --- |
| `--diff <left> <right>`, `-d` | Compares two files side by side, `left` read-only and `right` editable, in the window on `right`'s folder. Given two folders, it opens the folder compare in the window whose root holds `right`, or a new window on `right`'s parent; a folder and a file is an error. Asking again shows the same tab. |
| `--wait` | Waits until the files' tabs, or the diff's tab, have closed, then exits: for `EDITOR="tenmoku --wait"`, and with `--diff` for `git difftool`. |
| `--new-window` | Opens in a new window on the path's folder. |

To compare two files from the Project panel instead, right-click one and choose
**Select for Compare**, then right-click the other and choose **Compare with
Selected**; or select both and choose **Compare Selected**.
