![Skyward-Extra](assets/hero.png)

# Skyward-Extra

English | [简体中文](README.zh-CN.md)

Skyward-Extra is an extension built on Skyward, a from-scratch Rust Android recovery, with extra features and experiments.
It includes all of Skyward's features, plus some additional extensions.

<p align="center">
  <img src="assets/desktop-en.png" width="19%" alt="Desktop">
  <img src="assets/home-en.png" width="19%" alt="Home">
  <img src="assets/stopwatch-en.png" width="19%" alt="Stopwatch">
  <img src="assets/settings-en.png" width="19%" alt="Settings in dark mode">
  <img src="assets/about-en.png" width="19%" alt="About">
</p>

## vivo Y73s（PD2031）中文说明

本仓库是 Skyward 在 **vivo Y73s（PD2031 / V2031A，天玑 720 / MT6853，Android 10，内核 4.14.141，非 A/B 独立 recovery 分区）** 上的移植分支 `extra-web-061`，基于 [kirklin/skyward](https://github.com/kirklin/skyward) 0.6.1 与 skyward-extra 合并适配。关于本机署名：**By ovo落@coolapk**。

> 状态说明：下文标注「已实测」的均在 PD2031 真机上验证过；标注「未验证 / 实验」的只是已实现或已打包，**不要当作已可用**。本移植只针对上述机型与 Android 10 原厂系统，其他机型、其他 Android 版本不能直接使用（Android 11/12 的 keystore、gatekeeper 接口与 fscrypt 版本都不同，需要重新适配）。

### 与原版 Skyward / skyward-extra 的区别

原版 Skyward 面向小米等较新机型（Android 16/17、A/B 分区）；本分支为 PD2031 做了整套降级与适配，主要改动如下：

| 方面 | 本分支的改动 |
| --- | --- |
| 机型适配 | 新增 `devices/pd2031.toml`：1080×2400、density 480、Goodix 触摸（内核内置）、MTK DRM 显示、非 A/B 分区布局；原厂 recovery 为本地 dump（无 vivo OTA 包，配置里没有 `[stock]`，CI 打包矩阵跳过本机型，本地打包不受影响）；镜像保留原厂 vivo AVB footer，TEE 才能正确识别补丁级别 |
| 数据解密 | 按 Android 10 FBE 流程复刻：读锁屏数据库判断锁类型 → scrypt 派生 → gatekeeper 1.0（HIDL，Trustonic TEE）验证并签发 HAT → keymaster 4.0 解合成密码与 CE 密钥 → 内核 fscrypt v1。**无锁时自动用默认凭据解密、不弹密码框；有锁屏密码时输入密码解密**，两者均已实测通过。图案锁、HMAC 协商、合成密码 keystore 文件格式等细节均已处理 |
| Wi-Fi | MTK CONSYS 方案：`wmt_loader` / `wmt_launcher` 以 root 运行、写 `/dev/wmtWifi` 拉起 WLAN，固件预置到 `/etc/firmware`；支持保存网络与隐藏网络（0.6.1 上游功能）。已实测联网 |
| 浏览器 | 新增 WPE WebKit 图形浏览器（非文字浏览器）：真实合成帧呈现（gralloc / AHardwareBuffer + EGL）、视频播放、双指捏合缩放、浏览器设置（默认缩放比例、捏合开关、桌面版开关，默认手机版 UA；B 站移动版改写）、状态栏不与页面重叠。浏览器资源包约 51 MB，装不进 recovery 镜像，首次打开时经 Wi-Fi 下载到 `/data/wpe`：分片托管在 Gitee（`ovo-1145/wpe-pd2031-bundle-media11`，25 × 2 MiB），逐片与整包 SHA-256 校验、断点续传、国内镜像竞速。帧率与流畅度仍在优化中，不承诺所有网页 60 fps |
| 拼音输入法 | 新增中文拼音键盘：单行候选横滑显示 20 个、多字词优先、常用字/词频排序、隐藏键盘按钮与召回。排序仍在持续调优 |
| vivo 反 su 补丁（autopatch） | 内置菜单「vivo反su补丁(ovo移植)」：可勾选 su 限制 / mount fix / do_mount_check 三项（默认全选），刷前自动备份 boot 并校验 SHA-256，已打过补丁会提示无需备份。注意 mount fix 在部分内核上已知会 bootloop，刷前请确认 |
| Magisk | Magisk 模块管理、从 zip 安装等入口保留并适配本机分区布局 |
| 分区刷写 | 分区镜像刷写、备份/恢复、文件管理（含文件夹递归复制，跳过 socket 等特殊文件）适配非 A/B + 动态分区（super 无 `system_ext`） |
| 振动 | 经 `/sys/class/leds/vibrator` 驱动马达，长按、键盘等触感触发点已接通（未在真机上逐项验证强度） |
| fastbootd | 进入 fastboot 前先拉起 boot HAL 与 health HAL（原厂 init 规则要求 `recovery.fastboot_mode=1`），并带断连诊断日志；media15 真机测试未再出现连接一会就断开。刷机兜底仍可用 bootloader fastboot |
| 其他 | 弹窗阴影修复、设置搜索滚动优化、MTP 大文件传输修复（63 KiB 分块）、ADB/MTP 开关、日志导出、壁纸与桌面等 skyward-extra 功能保留 |

### 构建与测试（PD2031）

通用构建步骤见下文「构建」一节；PD2031 额外注意：

- **ramdisk 硬上限 67,108,864 B（64 MiB）**：ramdisk 地址 `0x47c80000` 到 tags 地址 `0x4bc80000` 只有 64 MiB，超限会截断 ramdisk 尾部文件、开机卡 logo。每次交付前必须检查 ramdisk 大小并留出余量（近期构建约 61.3 MB，余量约 5.8 MB）。
- 打包需要本地原厂 recovery dump 与 vivo AVB footer 做 hybrid 镜像，仓库里不含这些文件，也**不含**浏览器资源包分片与 `.img` 镜像。
- **测试只用 `fastboot boot <镜像>` 临时启动，不要直接刷入 recovery 分区**，确认无误后再考虑刷入；出问题重启即回到原 recovery。
- 解密测试时正确密码只输一次：gatekeeper 有失败次数限流，反复输错会被锁定更久。

### 已知限制

- **声音未解决（实验中）**：fastboot boot 时 LK 不加载 ADSP，声卡不注册；内核二进制补丁实验（让 ADSP 内存失败非致命）已打包，但扬声器出声**尚未在真机上证实**，音乐应用界面也未接通音频。不要指望当前版本有声音。
- 浏览器资源包依赖首次联网下载；Gitee 托管与镜像速度以真机日志为准。
- 仅适配 Android 10 原厂系统；刷入其他版本系统（如 Android 12 GSI）后解密等功能需要重新适配，未验证。
- 双系统、在线更新等上游功能在本机型上未做完整验证。


## Features

### Dual boot

![One phone holds two systems](slides/en/out/01-dual-boot.png)

![A switch rewrites only two partitions](slides/en/out/02-dual-boot-partitions.png)

How a second system is packaged and started is in
[How dual boot works](#how-dual-boot-works).

### Decryption

![Decrypt data with the screen lock](slides/en/out/03-decrypt.png)

### Installing

![Four kinds of packages from three places](slides/en/out/04-install.png)

Install scripts get `7za` and `zstd`, which ROMs with a super image compressed by
zstd use to flash it, and an `unzip` whose `-p` streams the image as it reads it.
They also get `avbctl` and `resetprop`, to turn off verified boot's checks and to
read and set properties.

A partition image is told by what it holds. Images of boot, init_boot,
vendor_boot, recovery, dtbo, vbmeta and of a whole super each go to their own
partition. One that holds an erofs, ext4 or f2fs filesystem goes to any logical
partition the running slot has in super, which is first made as large as the
image, as fastbootd makes it. An image that tells nothing of itself goes to the
partition its file is named after, as `modem.img` goes to modem, where the phone
has that partition in both slots or as a logical one in super. The name is read
up to its first dot and without a slot's suffix, so `system_a.sparse.img` is
named after system. An image adb sideload sends has no file name: where what it
holds does not tell its partition, the page lists every partition it can go to,
and it goes to the one you choose. The page shows the room each partition has
for the image, and a partition the image does not fit in can't be chosen. An
image in the sparse format is expanded as it is written. While a system update
waits to be merged, super and the logical partitions in it are not flashed.

### Online updates

![Update the system and Skyward online](slides/en/out/05-updates.png)

### Backup and restore

![Back up the system, apps, photos and IMEI](slides/en/out/06-backup.png)

### File manager

![Manage the phone's files in Skyward](slides/en/out/07-files.png)

### Terminal

![Run a root shell right on the phone](slides/en/out/08-terminal.png)

### Connecting a computer

![Move files and flash partitions over USB](slides/en/out/09-computer.png)

### Wiping data

![Every choice says what it wipes](slides/en/out/10-wipe.png)

### Replacing the stock recovery

![Skyward does what the system asks](slides/en/out/11-requests.png)

### Search

![Type a few letters to find a feature](slides/en/out/12-search.png)

### Advanced

![When something breaks, fix it here first](slides/en/out/13-tools.png)

### About phone

![Check battery health and charge cycles](slides/en/out/14-specs.png)

### Other features

- Reboot to system, recovery, fastboot, bootloader or EDL, and switch slots
- Light and dark themes
- 15 languages: 简体中文, 繁體中文, English, Türkçe, Русский, Українська, Español,
  Português (Brasil), Bahasa Indonesia, Tiếng Việt, Deutsch, Français, Italiano,
  Polski and 日本語. Skyward starts in the system's language where it speaks it,
  and in English otherwise

### Without a system

![Skyward starts even without a system](slides/en/out/15-no-system.png)

## Supported devices

| Device | Codename | Tested system version |
| --- | --- | --- |
| Xiaomi 17 Ultra | `nezha` | OS4.0.4.0.XPACNXM (Android 17) |
| Xiaomi 13 Ultra | `ishtar` | OS3.0.308.0.WMACNXM (Android 16) |
| REDMI K60 Pro | `socrates` | OS4.0.0.24.XMKCNXM (Android 17) |
| Xiaomi 15 Pro | `haotian` | OS3.0.309.0.WOBCNXM (Android 16) |

### 🚧 Under construction

These images are built from each phone's stock firmware and have not been tried
on the phone. They set up the screen, touch, Wi-Fi and vibration. The programs that
decrypting the data partition takes are read on the phone from the installed
system's own init scripts and service descriptions; what is read has been checked
against each model's stock firmware, and how those programs run on these models has
not been verified.

| Device | Codename | Built on |
| --- | --- | --- |
| 🚧 Xiaomi 13 | `fuxi` | OS3.0.309.0.WMCCNXM (Android 16) |
| 🚧 Xiaomi 13 Pro | `nuwa` | OS3.0.312.0.WMBCNXM (Android 16) |
| 🚧 Xiaomi 14 | `houji` | OS4.0.2.0.XNCCNXM (Android 17) |
| 🚧 Xiaomi 14 Pro | `shennong` | OS3.0.309.0.WNBCNXM (Android 16) |
| 🚧 Xiaomi 14 Ultra | `aurora` | OS3.0.308.0.WNACNXM (Android 16) |
| 🚧 Xiaomi 15 | `dada` | OS4.0.4.0.XOCCNXM (Android 17) |
| 🚧 Xiaomi 15 Ultra | `xuanyuan` | OS3.0.314.0.WOACNXM (Android 16) |
| 🚧 Xiaomi 17 | `pudding` | OS4.0.4.0.XPCCNXM (Android 17) |
| 🚧 Xiaomi 17 Pro | `pandora` | OS4.0.4.0.XBLCNXM (Android 17) |
| 🚧 Xiaomi 17 Pro Max | `popsicle` | OS4.0.4.0.XPBCNXM (Android 17) |
| 🚧 Xiaomi 17 Max | `byron` | OS3.0.310.0.WAFCNXM (Android 16) |
| 🚧 REDMI K80 | `zorn` | OS3.0.309.0.WOKCNXM (Android 16) |
| 🚧 REDMI K80 Pro | `miro` | OS3.0.305.0.WOMCNXM (Android 16) |
| 🚧 REDMI K90 | `annibale` | OS3.0.307.0.WPKCNXM (Android 16) |
| 🚧 REDMI K90 Pro Max | `myron` | OS4.0.4.0.XPMCNXM (Android 17) |
| 🚧 REDMI K90 Ultra | `warsaw` | OS3.0.309.0.WHPCNXM (Android 16) |
| 🚧 REDMI K100 Pro | `athens` | OS4.0.4.0.XPICNXM (Android 17) |
| 🚧 REDMI K100 Pro Max | `songyuan` | OS4.0.4.0.XGNCNXM (Android 17) |

## Extra features

Including: a desktop, a recovery, and a file manager.
The default interface of this project is the desktop. Tap the "Recovery" icon
to reveal all the original recovery features.
That's right — this Android recovery can read books, play music, and even play games!

## Installing Skyward

Skyward needs an unlocked bootloader. Download the zip for your phone from
[Releases](https://github.com/kirklin/skyward/releases), where each shows as the
phone's model and codename, such as Xiaomi 17 Ultra (nezha). Check it against
`SHA256SUMS`, unzip it, and flash the image inside to the recovery partition of
the slot the phone runs from, with the phone in fastboot mode:

```sh
unzip skyward-v0.6.1-nezha-OS4.0.4.0.XPACNXM.zip
fastboot flash recovery skyward-v0.6.1-nezha-OS4.0.4.0.XPACNXM.img
fastboot reboot recovery
```

Afterwards Skyward updates itself over Wi-Fi from its newest release, on the
Skyward update page in Settings; a newer image, unzipped, also installs from its own
Install page. With **Flash Skyward again** on, a system update or zip that writes
over the recovery partitions gets Skyward back in them.

adb in Skyward is a root shell that needs no authorization on the phone: anyone
with the phone and a cable can reach its storage while it is in recovery. **adb
debugging** in Settings turns it off, and it stays off across restarts until it is
turned on again; `adb sideload`, file transfer and fastboot work either way.

## How dual boot works

Skyward installs a second system beside the one in the phone's own partitions,
whether that is HyperOS or a custom ROM, and switches between them from **Dual boot**
on its home page. The second system's root is a file in the data partition that the
filesystem may neither move nor delete, read and written through the partition
itself; the boot images of both systems are kept in another such file. A switch
writes only the boot and init_boot partitions of the slot that starts next, and
keeps each step on /metadata first, so a switch cut off by a loss of power is
finished when Skyward next starts. vendor_boot, dtbo, recovery, vbmeta, the firmware
and super stay as they are, and the second system starts with the installed
system's vendor_boot and dtbo.

Before anything else writes the boot partitions, Skyward puts the installed system's
boot images back: an install, a slot switch, fastboot, a factory reset, and a backup
or restore of the boot partitions. The second system waits while a system update is
still to be merged, and backups of the data partition leave it out.

A second system installs from a zip on the Install page, as any other package does:

| File | What it holds |
| --- | --- |
| `system.toml` | `id`, `name`, `version` and `filesystem`; `init`, the program the root starts with, `/sbin/init` unless given; `minimum`, the least room the root takes, in bytes |
| `boot.img` | The kernel the bootloader starts |
| `rootfs.img` | The root filesystem's image, of the `filesystem` named |
| `init_boot.img` | Only for a system with a first ramdisk of its own |

A system without an init_boot image of its own starts from one Skyward makes. Its
program loads the installed system's first-stage kernel modules the way that
system's first stage loads them, with their soft dependencies and the settings the
kernel command line gives them, finds the root in the data partition, mounts it and
starts `init` there. If anything stops it, it brings Skyward up, as a failed start
of the installed system ends in the recovery: it leaves the reason in misc, unpacks
the ramdisk of the slot's recovery partition over its own, as the kernel unpacks it
when the bootloader starts the recovery, and hands over to Skyward's first program,
so Skyward comes up however the bootloader treats a restart. Skyward shows why, and
the second system still starts next until the user switches on Dual boot. A start
that stops moving restarts into the recovery instead, and a phone restarted before
the hand-over finds the same request in misc at its next start, which brings
Skyward up before anything else. Where Skyward comes up neither way, the phone stays
where it stopped, and never starts the same again and again. A system with a first
ramdisk of its own finds Skyward's program at `/skyward/map`, which lays the root
out as a block device and prints its node. Each switch to the second system writes
its init_boot image with the program of the Skyward that switches, so an updated
Skyward starts it with the new program.

A running system switches by writing `boot-recovery` with
`--switch_system=installed`, or `--switch_system=` and the second system's `id`, to
misc, and restarting into recovery. Where the bootloader starts the slot again, as
the 13 Ultra's can with a USB cable in, Skyward's program finds the request in misc
at the next start and brings Skyward up before anything else.

## Building

### On the computer, including Windows

The preview that draws every screen as a PNG builds and runs natively on
Windows, macOS and Linux. Install Rust with [rustup](https://rustup.rs/); the
toolchain version and the Android target are read from `rust-toolchain.toml`.
Nothing else is needed to look at or change the interface:

```sh
cargo run --release -p skyward-preview -- preview-out --lang en
```

Pass an output directory as the first argument; `--lang` takes a locale such
as `en` or `zh-CN`. The whole workspace — preview, packer, unit tests, and
both lints — checks, builds and runs natively on Windows with just Rust. A
few tests assert Unix file semantics and are skipped there; CI still runs
them on Ubuntu.

To build the phone binaries and lint their target, add the Android NDK r29
and cargo-ndk (no WSL needed either):

```sh
export ANDROID_NDK_HOME=/path/to/ndk ANDROID_NDK_ROOT=$ANDROID_NDK_HOME
CARGO_INCREMENTAL=0 cargo ndk -t arm64-v8a --platform 30 clippy --locked --workspace --all-targets -- -D warnings
```

### For the phone

Skyward builds with the version of Rust that `rust-toolchain.toml` names, with its
`aarch64-linux-android` target, the Android NDK r29 and
[cargo-ndk](https://github.com/bbqsrc/cargo-ndk). The recovery service is built for
the phone, and the packer for the computer:

```sh
cargo ndk -t arm64-v8a --platform 30 build --release -p skyward
cargo ndk -t arm64-v8a --platform 30 build --release -p asmoday
cargo build --release -p skyward-pack
```

The phone runs two programs: `skyward` is the system, and `asmoday` is the
watcher init starts as `recovery`. It starts the system in a child and owns the
panel (the startup menu and the failure screens) while there is no system to do
it. Keeping them as two binaries means a rebuild of the system cannot touch the
watcher.

The second system's first program runs before any library is there to load, so it
is built as a static program:

```sh
RUSTFLAGS="-C target-feature=+crt-static" cargo ndk -t arm64-v8a --platform 30 build --release -p skyward-system-init --target-dir target/system-init
```

The packer takes the stock recovery partition out of the build's full update
package on Xiaomi's server, reading only the part of the package the partition is
in, and checks its SHA-256 against the device file:

```sh
target/release/skyward-pack stock --config devices/nezha.toml --out target/stock/nezha/recovery.img
```

Then it builds the image on top of it:

```sh
target/release/skyward-pack recovery \
  --stock target/stock/nezha/recovery.img \
  --asmoday target/aarch64-linux-android/release/asmoday \
  --binary target/aarch64-linux-android/release/skyward \
  --system-init target/system-init/aarch64-linux-android/release/system-init \
  --config devices/nezha.toml \
  --font resources/fonts/MiSansVF.ttf \
  --mono resources/fonts/KirkMono-Regular.ttf \
  --mono-license resources/fonts/KirkMono-OFL.txt \
  --out target/skyward-nezha.img
```

Tests and lints run on the computer; what runs only on the phone is linted for it:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo ndk -t arm64-v8a --platform 30 clippy --workspace --all-targets -- -D warnings
```

The tests whose names start with `on_the_phone` make filesystems, mount them and
set encryption keys, which only a phone does. With a phone in Skyward attached over
adb, its data partition open, `cargo ndk` pushes each test program to the phone and
runs it there, one test at a time:

```sh
cargo ndk -t arm64-v8a --platform 30 test -p skyward -p skyward-block -p skyward-files -p skyward-install -p skyward-mtp -p skyward-vab on_the_phone -- --test-threads=1
```

`skyward-preview` draws the pages on the computer, as PNG files, without a phone:
each page whole, as a long screenshot shows it, in the states it can be in, and the
screen at moments of touches and motion. `--lang` picks the language by a locale
such as `en` or `zh-TW`:

```sh
cargo run --release -p skyward-preview -- target/preview --lang en
```

### Translations

Each language's texts are one file in `crates/skyward-ui/locales`, named by its
locale: `tr.toml`, `pt-BR.toml`. `en.toml` is the reference, with a comment on
where each text shows. The build reads every file and stops on a text that is
missing, or that names a value in braces the English text does not.

To correct a translation, change its text in the language's file. To check how it
looks, draw the pages in that language with `skyward-preview --lang`. With each
page, it says which texts did not fit their place: `cut short in` for a text that
ends in an ellipsis, `set at 80% in` for a label set smaller to fit its key, button
or slider, `past the edge in` for a text that runs off the screen, and `overlap in`
for two texts that run into each other.

## License

[AGPL-3.0-or-later](LICENSE)
