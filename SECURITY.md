# Security Policy

## Supported versions

Pre-release: the latest `main` is the supported version.

Once stable releases are published: the latest stable release is
supported. Older versions get no guaranteed fixes, and there is no LTS.

Reports against older versions are still welcome — include the version
(or commit SHA) so the report can be triaged.

| Version | Supported |
|---|---|
| latest `main` / latest stable release (once published) | ✅ |
| older versions | ❌ no guaranteed fixes |

## How to report

- Email the maintainer privately: **aaronroquefonseca@gmail.com**.
- Include: `ltd` version (or commit SHA), device VID:PID, distro,
  kernel (`uname -r`), and debug logs (see below).
- Do **not** open a public issue for a suspected vulnerability.
- Expect acknowledgment within 7 days. Disclosure timing is coordinated
  with the reporter; this is not a promise of a fix by any specific date.

Out of scope: vulnerabilities in the Linux kernel HID stack, `libinput`,
systemd/udev, or distro packaging toolchains — report those upstream,
but tell us if `ltd` needs a workaround.

## Debug logs for reports

The driver reads its log level from the config file
(`config::init_logging` in `src/config.rs`); `RUST_LOG` is ignored.

1. Set in `/etc/linux-trackpad-driver/config.toml`:
   `log_level = "debug"` (applies live; a user file can override it)
2. To include startup: `sudo systemctl restart linux-trackpad-driver`
3. `journalctl -u linux-trackpad-driver.service`

Redact sensitive info before sending, and send logs via the private
report email above — never post sensitive diagnostics publicly.

## Failure fallback

If the USB proxy path fails, it releases the evdev grab and the device
falls back to kernel passthrough (`src/proxy.rs`).

On Bluetooth, initialization, reconnect and resume never unbind the HID
driver. The enhanced proxy suppresses duplicate physical events with its
reversible evdev grab after the source and virtual pointer are ready.
Failed attachment leaves native input available; detach or source disconnect
releases the grab. Reconnect and resume one-shots own no proxy and leave
Bluetooth driver bindings alone, including when the daemon is absent.
An older release may already have unbound the device; reconnecting the
trackpad restores the kernel interfaces in that case. The Bluetooth path
remains experimental and is not yet hardware-verified with this rewrite
(issue #42).

With `[touchpad] device` set (off by default), the daemon also grabs one
built-in touchpad (`src/touchpad.rs`). It never picks a touchscreen,
tablet, virtual device or external USB/Bluetooth pad, and takes none when the setting is
ambiguous. The grab ends on every read or output error, on shutdown, and in the
kernel when the process dies. If the input thread hangs while handling
input, the daemon loop releases the grab itself and exits. Killing the process
gave the native touchpad back on one laptop; the other cases are tested with
fakes only. On a pad whose haptics it controls, it also opens the pad's hidraw
node to switch the pad's own click feedback off and on.

## Privileges and attack surface

The shipped systemd units run as root (no `User=` directive) to access HID
and input devices. There is no privilege dropping via users today. What
*is* in place since finding #19 is an incremental systemd sandbox subset,
chosen restriction-by-restriction against the daemon's audited access and
pinned by `tests/packaging.rs`:

- Filesystem: `ProtectSystem=strict` (API FS `/dev`, `/proc`, `/sys`
  stay usable, so hidraw/evdev/uinput reads+writes, sysfs discovery
  reads, and the `/etc` config read are unchanged; the writable `/run`
  socket dir comes from `RuntimeDirectory=linux-trackpad-driver`, not
  from a general `/run` exemption), `ProtectHome=yes` on the one-shots,
  `ProtectHome=read-only` with `/root` and `/run/user` inaccessible on the
  daemon (it reads the active user's config), `PrivateTmp=yes`,
  `ProtectKernelTunables=yes`, `ProtectKernelModules=yes`,
  `ProtectControlGroups=yes`, `ProtectHostname=yes`, `ProtectKernelLogs=yes`.
  `ProtectClock` is deliberately deferred (all three units): on pre-v252
  systemd (e.g. Ubuntu Jammy) `ProtectClock=yes` adds an RTC-only device
  allowlist that denies `/dev/hidraw*`, `/dev/input/event*`, and
  `/dev/uinput` (upstream systemd#25075, fixed in v252). Time access stays
  read-only without it; re-add only with a systemd version floor plus
  hardware validation.
- Privilege: `NoNewPrivileges=yes` (the only child processes are `loginctl` and `pkcheck`, see below),
  `RestrictSUIDSGID=yes`, `RestrictRealtime=yes`, `LockPersonality=yes`,
  `RestrictNamespaces=yes` (no namespace creation; the hotplug monitor only
  binds netlink).
- Sockets: `RestrictAddressFamilies=AF_UNIX AF_NETLINK` on the daemon (the
  only families used in `src`: `AF_UNIX` lock and control sockets, `AF_NETLINK` hotplug
  monitor — no `AF_INET`/`AF_PACKET` anywhere); `AF_UNIX` only on the
  reconnect/resume one-shots, which never open the netlink monitor.
- `[touchpad]` needs no sandbox or udev change: it uses the same evdev, uinput
  and sysfs access as the Apple path.
- The one-shots read only the system config (`LTD_CONFIG`, default
  `/etc/linux-trackpad-driver/config.toml`). The daemon also reads one user
  file, see below.

### The user config file is untrusted input

The daemon reads `~/.config/linux-trackpad-driver/config.toml` of the user who
is active on `seat0` (`src/reload.rs`), and only that user's:

- The reader thread switches its file permissions to that user (`setfsuid`,
  `setfsgid`, no supplementary groups) before it opens anything, and reads
  nothing if the switch fails. A symlink therefore reaches only what the user
  could read anyway.
- Only regular files up to 64 KiB are read, opened without blocking, on a
  thread of their own: a FIFO, device, huge file or hung network home cannot
  stall input or shutdown.
- Errors in the journal name the file and line, never its content. The one value
  that can appear there is the touchpad name from `[touchpad] device`, when no
  such pad exists; control characters in it are refused.
- Values go through the same strict parser and range checks as the system file.
  No key names a path, command or host. `[device]`, the only section that
  writes to the hardware for everyone, is ignored. What remains is that user's
  own click map, feel, log level, and through `[touchpad]` which built-in touchpad
  the driver takes over and how strong its haptics are. A program running as that
  user can thus change which keys their clicks send, on that seat only.
- The settings stop applying when another user, or nobody, becomes active. A
  gesture in progress at that moment ends first.

Setting `LTD_CONFIG` on the unit (`systemctl edit linux-trackpad-driver`) turns
user files off; `ProtectHome=yes` can then be restored there as well.

Verification so far: `systemd-analyze verify` on all three units, the full
cargo gates (`fmt --check`, `clippy -D warnings`, `cargo test`), and a
source audit that every restricted facility is unused (no setuid/setgid, no realtime scheduling, no namespace creation, no
non-Unix/netlink sockets, no sysfs writes — discovery and evdev resolution
are read-only). Hardware re-validation on a real pad (hidraw init +
evdev grab + uinput creation under the sandboxed unit) has NOT been done
here and is required before claiming containment: install the unit, run
`ltd doctor`, exercise touch/clicks, suspend/resume, and hotplug, then
confirm no `AVC`/denial lines in `journalctl -u linux-trackpad-driver`.

Deliberately NOT done (follow-ups, each needs a device-access refactor plus
that hardware validation — do not paste blindly):

- `User=`/`DynamicUser=`: `/dev/hidraw*`, `/dev/input/event*`, and
  `/dev/uinput` are root-gated; dropping root needs a udev `uaccess`/group
  + supplementary-groups design.
- `DevicePolicy=`/`DeviceAllow=`/`PrivateDevices`: dynamic hidraw/event
  numbering plus uinput node creation need cgroup device rules proven on
  hardware.
- `CapabilityBoundingSet=`: root currently relies on DAC override for
  `/dev`; shrinking caps is part of the same device-access refactor.
- `SystemCallFilter=`: the daemon is ioctl-heavy (`HIDIOCSFEATURE`,
  `EVIOCGRAB`, `UI_DEV_CREATE`); the allowlist must be validated on hardware.
- `ProtectProc=`/`PrivateUsers=`: `ltd doctor` reads `/proc/net/unix`, and
  ID-mapping changes device visibility.

What is in place today:

- Monitor refresh rates are read from `/dev/dri/card*` with read-only mode
  queries, at most every 5 seconds while the trackpad is used, and only with
  `output_rate_hz = "auto"` (`src/display.rs`). With no compositor running,
  opening the card briefly makes the daemon its DRM master; it gives that up
  at once, but a compositor starting in that instant could see `EBUSY`.
- No network listener or remote API. A local Unix socket is used for single-instance locking and daemon liveness detection.
- A second one, `control.sock`, describes the trackpads and settings to an app of
  the user who is active on `seat0` ([docs/CONTROL.md](docs/CONTROL.md),
  `src/control.rs`). No request can write or name a file, press a key or run a
  command. Settings can be tried for up to a minute, which allows no more than the
  same app could do by writing the user file, and is refused when user files are
  off. Touches can be watched, also while other apps are used, and with
  them, for example, taps on an on-screen keyboard. So watching, trying settings
  and playing feedback need the user's permission: polkit asks for their password
  in a dialog that names the program (`src/control/permission.rs`), and the answer
  counts for one connection. This stops programs that would do it unnoticed. It
  does not stop one that takes over an allowed app or tricks the user into
  allowing it, as other programs of the same user can: the program named in the
  dialog can be another one than the one that gets the permission. At most one
  dialog per second is opened, whoever asks. A user change disconnects every app
  and ends every permission. Until the daemon notices the change, normally within
  tens of milliseconds, touches can still reach an app the previous user allowed. Touches are read only
  while an app asks for them and logind says the screen is unlocked, which the
  daemon checks each second with `loginctl`; no answer for two seconds counts as
  locked. Every local user can connect, because the
  daemon checks the peer's user id (`SO_PEERCRED`) itself and answers nobody
  else. Requests, connections and unsent output are limited, and its thread
  shares only a snapshot with the rest of the daemon. The active user learns the
  serial numbers and Bluetooth addresses of the connected trackpads and the
  system file's settings and errors.
- No secret storage.
- HID report lengths are validated before parsing (`src/apple_parse.rs`).
- The USB proxy never swallows input it cannot re-emit: grab failure,
  pump loss, or detach returns the device to passthrough.

If you find a memory-safety or privilege issue (out-of-bounds parse,
unsafe block misuse, over-permissive udev rules/service unit), that is
a genuine report — send it per above.

## No security through obscurity (HID note)

This driver talks to USB/Bluetooth HID devices via raw feature reports
(`02 01`, `21 01`, `99 F2 XX`) and `/dev/hidrawN`. The protocol bytes are
documented in `docs/RESEARCH.md` and the source on purpose:

- Hiding report IDs or init sequences provides **no** real protection —
  anyone with the hardware and `usbmon`/`btmon` can capture them.
- Real security here means the items in the previous section.

## Secret hygiene

No credentials, tokens, or private keys belong in this repo (code, docs,
configs, or history). PRs must confirm a clean diff; maintainers run a
`git log -p` secret-pattern scan before releases (see `docs/RELEASING.md`).
