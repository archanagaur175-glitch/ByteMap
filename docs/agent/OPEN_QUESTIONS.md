# Open Questions (for the owner — answered questions move to DECISIONS.md)

- Q2 CLOSED (2026-11-17): P1.T7 spike ran by the owner — 527,391 entries/s on real C: (1.73M entries, 3.28 s scan). MFT feasible; see DECISIONS.md.
- Q4 CLOSED (2026-12-01, owner-approved single-pass switch): the whole-volume MFT path now loads `$MFT`
  in ONE pass (`ntfs_reader::Mft::new`) instead of two (`MftScan::new` index + `next_chunk` stream), then
  streams every live record from that in-memory copy. Measured on real `C:\` (release helper + release
  bench, 1,743,791 entries): `[mft] stream_ms=4276 entries/s=407808` -> `speed_gate=passed (target >= 333k
  entries/s)`, with `[walker] entries=1671574 ... entries/s=47127`, `gap=72217 gap_pct=4.320%
  walker_denied=557 sanity=explained`. Three full gate runs passed on this build (532,124 / 465,376 /
  407,808 entries/s); `--mft-only` runs measured 395k-543k.
  Recorded honestly, not smoothed over: two full runs of the SAME binary failed (258,030 and 47,924
  entries/s). Both ran immediately after the bench's walker tier had pulled ~1.6M file records through the
  OS cache, which evicts the 2.4 GB `$MFT`; the tier is then disk-bound, and the 5.2 s budget (1.74M /
  333k) cannot cover a cold 2.4 GB read. Warm cache: 400-543k. So the gate is met on a normal run but is
  cache-sensitive on a 2.4 GB MFT - it is not a guaranteed floor on this volume size.
  Cost: the helper holds ~2,360 MB resident while a volume scan runs (scales with the MFT), released when
  the scan ends. The crate's reader allocates with `try_reserve`, so a `$MFT` larger than RAM returns
  `AllocationTooLarge` and the helper falls back to the two-pass stream (~300k) instead of dying.
  Where the time goes (throwaway elevated probe, deleted after use): `MftScan::new` 2,162 ms + `next_chunk`
  1,797 ms vs `Mft::new` 2,363 ms + `files()` 21 ms. The 333k gate came from the P1.T7 spike, which timed
  only the `next_chunk` loop (its "volume opened in 3.36 s" was printed separately), so 333k was never an
  end-to-end number - it is now met end to end anyway.
  Rejected: lowering the gate, claiming a pass from warm `--mft-only` runs alone, and dropping MFT.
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
