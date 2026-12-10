# multiwindow-rar-nav fixtures

Real archives for backlog 1.270 (Ctrl+Up/Down tree-order navigation from a RAR in a
multi-window separate window). RAR cannot be written from Rust, so the files are
checked in. Copied from the backlog 1.99 sample set generated on 2026-08-21; each page image
draws the archive name and page number (no third-party content).

| File | Kind | Open path |
| --- | --- | --- |
| `01-direct.rar` | non-solid RAR, images only | direct read |
| `02-solid.rar` | solid RAR | conversion to ZIP |
| `06-control.zip` | ZIP control | native |
| `08-direct.cbr` | non-solid RAR with the `.cbr` extension | direct read |

Used by `folder_tree::tests::rar_nav_*`, `app::multiwindow_scenario_tests::multiwindow_rar_nav_*`
and `scripts/ui-smoke.ps1 -Scenario MultiWindowRarNav`. Tests copy them into a temp directory.

`app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_rar_*`
also uses these books for wheel/canvas-click boundary navigation versus Ctrl+Down.
The chapter tests derive a temporary RAR from `01-direct.rar`: keep its four stored
PNG payloads, rename file headers into `01巻/` and `02巻/`, and repair header CRCs.
The cached chapter case sets the main-header solid flag, following the existing
RAR header-adaptation tests, then uses the built-in converter to make the cache.
No external archiver is needed to run these tests.

The `boundary_advance_1023_rar_detached_*` tests cover linked F12 and independent
physical readers, with a sibling context and unchanged main-state checks for the
independent reader. They retain the documented physical-navigation restrictions:
uncached solid books are skipped, and internal chapters are left for the next
physical book. A readable third RAR bounds the skip test's filesystem search.

The `boundary_advance_1023_rar_nested_*` tests create an outer RAR or ZIP containing
`01巻.rar` and `02巻.rar`, using `01-direct.rar` as each member's bytes. The outer
RAR uses stored RAR5 file blocks with calculated sizes and CRCs. Both cases drive
the built-in recursive conversion and open the resulting inner-book list before
testing the last-page input routes. No fixture binary or external compressor is added.

`boundary_advance_1023_rar_subfolders_only_*` tests navigation into a next book
whose root contains only `01巻/` and `02巻/`, requiring fullscreen to continue in
the first chapter. Ordinary grid Enter is a separate branch-list control.
`boundary_advance_1023_rar_preflight_repaint_*` separates the late DFS-to-RAR
classification handoff from an already admitted physical preflight. Headless
frame-phase probes clear old repaint debt and use real DFS/classification results;
only the slow-preflight probe holds a controlled reply to remove worker timing races.
