# MEDIA18 — 4accccc/OrangeFox fastbootd transplant

Deliverable skyward-extra-web-pd2031-b7716d4b.img
SHA256 b7716d4b330ef82867c4f5480a5bd2157fde4e6eb3f9fe801609849edc2d706e
100,663,296 B. Ramdisk 60,988,402 B, margin 6,120,462 B vs
67,108,864 limit, overflow 0. 01568d2f backed up
backups/hybrid-01568d2f.img. UNTESTED, fastboot boot only.

## Why

Stock vivo fastbootd hardcodes locked=true (mov w0,#1;ret), so
flashing fails on ovo's unlocked PD2031. Ovo insisted on the
OrangeFox (4accccc, AOSP 12.1) fastbootd instead.

## Transplant (ramdisk surgery on media17)

- system/bin/fastbootd: vivo 125,992 B -> OrangeFox v44
  1,244,528 B.
- Minimal symbol-closure libs from OrangeFox ramdisk into
  system/lib64/fox-fbd/: android.hardware.boot@1.1.so,
  android.hardware.fastboot@1.1.so, libcutils.so, libfs_mgr.so,
  libhidlbase.so, liblp.so, libutils.so (1,853,176 B total).
  Determined by iterative undefined-symbol analysis against the
  Skyward ramdisk: only boot@1.1/fastboot@1.1 were absent, plus
  A12 symbols in fs_mgr/lp/hidlbase/utils/cutils. Remaining
  undefined are weak sanitizer symbols.
- init.rc fastbootd service: setenv LD_LIBRARY_PATH
  /system/lib64/fox-fbd (other services keep A10 libs).
- HALs unchanged: stock boot@1.0-service + health@2.0 (same as
  OrangeFox used; no fastboot@1.1 impl existed there either).
- Repacked cpio gzip -9 (smaller despite additions), sections
  shifted, footer vbmeta_offset adjusted.

## Verify

verify_probe_image_wpe.py: 50 PASS, 1 failure
'packed vs hybrid identical before vbmeta_offset' — identical
result on media17 01568d2f (pre-existing, packed is pre-kpatch).

## Retest

fastboot boot ONLY. Enter fastbootd, `fastboot getvar unlocked`
expect yes, idle minutes, then try flashing a small partition
image ovo chooses (backup first). If fastbootd fails to start,
pull recovery log (linker errors) and rollback 01568d2f.
