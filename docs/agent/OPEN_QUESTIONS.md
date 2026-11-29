# Open Questions (for the owner — answered questions move to DECISIONS.md)

- Q2 CLOSED (2026-11-17): P1.T7 spike ran by the owner — 527,391 entries/s on real C: (1.73M entries, 3.28 s scan). MFT feasible; see DECISIONS.md.
- Q4 OPEN - MEASURED AND FAILED (2026-11-29): the P6.T4 whole-volume gate was run for the first time on
  this machine (release helper + release bench, real `C:\`, helper already elevated):
  `[mft] volume=C:\ entries=1755320 logical=313469981612 stream_ms=7801 entries/s=225012`
  `[walker] volume=C:\ entries=1683228 (files=1418525 dirs=264703 denied=552) elapsed_ms=53708 entries/s=31340`
  `BENCH-MFT mode=whole-volume walker_entries=1683228 walker_per_sec=31340 mft_entries=1755320 mft_stream_ms=7801 mft_per_sec=225012 count_drift=4.283% sanity=FAILED speed_gate=FAILED (target >= 333k entries/s)`
  So MFT is **7.2x faster than the walker** (225,012 vs 31,340 entries/s) but **below the 333k gate**, and
  `count_drift` is 4.283% against a 1% sanity limit. Q4 stays OPEN and the speed gate must NOT be claimed
  met. Two separate things need an owner decision:
  (a) speed: 225k/s is measured with the helper writing one `Record` frame per entry through a 4 KB pipe.
  Options: optimize the stream (batch frames / larger pipe buffers / fewer per-record allocations), lower
  the gate to a number this machine proves, or drop the MFT tier for v0.1.0 and ship the walker.
  (b) drift: MFT counts 1,755,320 entries vs the walker's 1,683,228. The gap is expected in direction -
  MFT sees names the walker skips (denied dirs, reparse points, hardlink names) - but 4.283% is not
  "drift", it is a different metric. Either the sanity check is redefined with owner approval (e.g.
  compare against an MFT-derived expectation, or widen to a documented bound), or the tier is declared
  not parity-checkable and the bench reports the counts without a pass/fail. Do not silently relax it.
- Q5 CLOSED (2026-11-19): snapshot codec = **hand-rolled versioned packed LE** (u16 version header, string
  arena, node arena, category map, scan metadata) compressed with **zstd** (already a workspace dep, used by
  bytemap-actions), same style as the view/orbit/strata codecs. bincode is NOT used: 3.0.0 (2025-12-16) is a
  TOMBSTONE release (lib.rs is only a compiler error) and 2.0.1 is abandoned. No new dependency. See DECISIONS.md.
- Q6 CLOSED (2026-11-29): P8.T3 **USN refresh is now proven on a real volume, elevated, end to end**
  through the app (dev build, driven over the WebView2 CDP port; the helper was spawned by the app's
  normal `ensure_helper` path and ran elevated).
  1. Scan `C:\` with the MFT tier -> `tier=mft`, 1,757,352 nodes (1,482,706 files / 274,646 dirs),
     `elapsedMs=14975` (debug build — not a speed number), `denied=15`.
  2. Save -> `bytemap-1795936166.bms`, 32,683,810 bytes, `refreshable=true` (so the journal checkpoint
     round-tripped through the snapshot).
  3. Changed `%TEMP%\bytemap-q6`: created `added2.txt`, appended to `update.txt`, deleted `keep.txt`,
     renamed the FILE `renamed.txt` -> `renamed2.txt`.
  4. Refresh -> **succeeded**: `added 5, removed 2, updated 6, unresolved 0, facts 22`,
     `nodesBefore=1757352 -> nodesAfter=1757355`, new snapshot `bytemap-1795936182.bms`, refreshed tree
     loaded (`totalLogical` 312,970,140,850 -> 313,002,831,592). The extra added/updated counts are
     Windows writing its own files (Defender/logs) during the window — the delta is not limited to my
     four edits, which is expected on a live volume.
  5. Renamed the FOLDER `%TEMP%\bytemap-q6` -> `bytemap-q6-moved`, refreshed the new snapshot ->
     **refused** with `a folder was renamed or moved since this snapshot; run a full scan`, and the
     snapshot file was left untouched.
  Getting here found and fixed two real bugs (both committed): the helper's named pipe had the default
  elevated DACL, so the Medium-integrity app could never connect and EVERY MFT scan silently fell back
  to the walker (fixed with an SDDL descriptor granting SYSTEM + Administrators + the current user SID,
  plus a Medium/no-write-up label); and the helper's `Done.entries` tally omitted the synthesized root
  record, which the bench (and any future client) rejects as a mismatch.
  Test artifacts removed afterwards: dev app + helper stopped, snapshots deleted, `%TEMP%\bytemap-q6*`
  deleted, empty `%LOCALAPPDATA%\ByteMap` removed, no processes, CDP port closed. The temporary
  `additionalBrowserArgs` debug setting used to reach CDP was reverted; `tauri.conf.json` is back to the
  committed state.
- Q7 CLOSED (2026-11-28): P9.T5's written gate asked for a fresh Win11 VM, but the owner chose a current-machine test and
  then accepted that evidence ("accept this current-machine evidence and close P9.T5/Phase 9"). The cycle PASSED: silent
  install exit 0, no UAC; files + HKCU key + shortcuts correct; app launched as `ByteMap` and closed cleanly; silent uninstall
  removed key/files/shortcuts; a dummy snapshot survived uninstall; no leftover processes. The fresh-VM run is explicitly
  WAIVED, not met — do not describe a fresh-VM gate as passed. P9.T5 and Phase 9 are closed on this basis.
- Q8 CLOSED (2026-11-28, option B): the install dir is now separate from the app data dir. Owner chose B, then approved
  the implementation. `src-tauri/nsis/installer.nsi` is a copy of the Tauri CLI v2.12.4 template (pinned raw file, SHA256
  `8AE02C66F8ADB4A0D15D97F984FBACD2B44262D8A4D03FEFAF6177F67F7008E5`) with a header note and ONE functional change:
  `StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCTNAME}"` instead of `$LOCALAPPDATA\${PRODUCTNAME}`; wired via
  `bundle.windows.nsis.template` = `nsis/installer.nsi`. Verified: install -> `%LOCALAPPDATA%\Programs\ByteMap`
  (exes + uninstall.exe), HKCU `InstallLocation` and both shortcuts point there, app launches as `ByteMap`; reinstall
  reuses the same folder; uninstall removes the whole program folder, HKCU key and shortcuts while `%LOCALAPPDATA%\ByteMap`
  snapshots/exports survive. New installer 2,528,779 bytes SHA256 `00CB36997B4624452363F8A4E8752D0D385C51FFB55373D6B71FFF5CB3FF859E`.
  Known leftovers (documented, not fixed): the uninstaller's "delete app data" checkbox still targets the bundle-id folder,
  not `%LOCALAPPDATA%\ByteMap`; `HKCU\Software\ByteMap\ByteMap` (previous install location) is only removed when that
  checkbox is ticked. The template must be re-synced on any Tauri CLI upgrade. See DECISIONS.md.
