# MEDIA23 — fastbootd _Unwind_Resume@LIBC_R: full OrangeFox A12 runtime for the daemon

Deliverable skyward-extra-web-pd2031-ca798ada.img
SHA256 ca798adaf96d10937310a42a8baad3dfab6615d12f684b4b4f9888b6a98b9d24
100,663,296 B, ramdisk 62,776,501 margin 4,332,363 overflow 0.
010c4cd7 backed up backups/hybrid-010c4cd7.img.
Verify 50 PASS + 1 pre-existing failure (packed vs hybrid, same
media17-22). Independent diff vs media22: kernel identical, cpio
+7 entries (fox-fbd linker64 0755 + libc/libc++/libm/libdl/
ld-android/libselinux 0640), only init.rc changed, no '.' entry.
Surgery: build/phase5-probe/surgery_media23.py (extracts the A12
runtime from OrangeFox v44 ramdisk-recovery.img).

## What ovo's logs prove (recovery-d0978817.log etc.)

- fastbootd still crash-looping at load, now with the exact fatal:
  CANNOT LINK EXECUTABLE "/system/bin/fastbootd": cannot locate
  symbol "_Unwind_Resume" referenced by "/system/bin/fastbootd".
  init.svc.fastbootd=restarting, ffs.ready=0, state=none; direct
  bind fails ENODEV because no daemon ever writes descriptors.
- Media21's closure was version-blind and its claim "_Unwind_Resume
  is in A10 libc" was wrong: A10 libc does not export it at all.
  Version-aware closure (40 libs): exactly 3 missing versioned
  symbols — _Unwind_Resume@LIBC_R (fastbootd),
  getfilecon@LIBSELINUX_R + setfscreatecon@LIBSELINUX_R (fox
  libfs_mgr). A10 libselinux exports those two unversioned only.
- A10 linker also ignores DT_RELR in the A12 libs ("unused DT
  entry type 0x23/0x24/0x25" warnings), so even with symbols
  resolved, relative relocations would be skipped.
- Audio: NO verdict in these logs. Boot went straight to Fastboot
  (misc --fastboot), left at ~62 s, decrypt started ~66 s and the
  log ends there — before vendor mount / audio-probe. Probe from
  media22 is unchanged; retest must wait for bring-up and export
  the log after the tone window.

## Fix

Transplant the OrangeFox A12 runtime for fastbootd only into
system/lib64/fox-fbd/: libc.so (1,013,072), libc++.so (700,400),
libm.so (221,072), libdl.so (13,728), ld-android.so (9,392),
libselinux.so (101,024), linker64 (1,780,448, 0755). init.rc:
service fastbootd /system/lib64/fox-fbd/linker64 /system/bin/fastbootd
(LD_LIBRARY_PATH already fox-fbd for this service only; all other
services keep the A10 runtime/linker). Version-aware closure with
these libs: 40 libs, 0 missing, 0 missing libs.

## Retest (fastboot boot ONLY, never flash)

1. fastbootd: `fastboot getvar unlocked` (expect yes), idle
   minutes, small-partition flash only after backup.
2. Audio: boot normally (not straight to fastboot), wait ~1-2 min
   for 440 Hz tone, then export recovery log (audio-probe
   SUMMARY/VERDICT) either way.
3. Regression: touch, no-lock decrypt, mtp,adb after leaving
   fastboot.
Rollback 010c4cd7.
