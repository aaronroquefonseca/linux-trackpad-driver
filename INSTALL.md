# Install notes — udev rules + systemd units

On NixOS, skip the manual install and use the [NixOS module](#nixos).

The steps below put the files where the packages put them. To switch to a
package later, remove them first: pacman refuses to overwrite files it did not
install.

Up to 0.1.7 these notes copied the units and udev rules to
`/etc/systemd/system` and `/etc/udev/rules.d`. Copies there hide the packaged
files, also after updates. `ltd doctor` shows them and how to remove them.

Binary: `ltd` (built via `cargo build --release`; binary path
`target/release/ltd`). The rules and units below assume it is installed as
`/usr/bin/ltd`. Adjust paths if installed elsewhere.

```sh
cargo build --release
sudo install -m755 target/release/ltd /usr/bin/ltd
```

First-run check (read-only — scan + config + socket, never touches HW):

```sh
ltd doctor
```

## Fedora (`.rpm` from GitHub Releases)

Download the RPM for Fedora (`x86_64`) from the
[latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest),
then run these commands in that folder:

```sh
sudo dnf install ./linux-trackpad-driver-[0-9]*.x86_64.rpm
sudo systemctl enable --now linux-trackpad-driver.service
```

For other arches, or to inspect every step, use the generic source build
below (`cargo build --release`, then install the binary, rules, units, hook
and default config with the commands in each section below). No Fedora
dependency list is given here on purpose: the driver itself links no extra
system libraries (all dependencies in `Cargo.toml` are pure Rust plus `libc`).

## NixOS

The repo provides a flake for x86_64 and aarch64 Linux. It builds from source
at the revision in your `flake.lock`. To try the CLI without starting a service,
run `nix run github:aaronroquefonseca/linux-trackpad-driver -- --version`.

In your existing `flake.nix`, add the `ltd` input, include it in the arguments
to `outputs`, and add its module to your host. Keep your existing host name,
inputs and modules. For example:

```nix
{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
  inputs.ltd.url = "github:aaronroquefonseca/linux-trackpad-driver";

  outputs = { nixpkgs, ltd, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      modules = [
        ./configuration.nix
        ltd.nixosModules.default
      ];
    };
  };
}
```

In `configuration.nix`, inside the outer braces, add:

```nix
services.linux-trackpad-driver = {
  enable = true;
  # enableStudio = true;  # Optional settings app
  # settings.click.sensitivity = 48;
};
```

Rebuild as usual, for example `sudo nixos-rebuild switch --flake .#my-host`.
The module starts the driver, loads `uinput` and sets up hotplug and resume.
Run `ltd doctor` to see which trackpads it found. Laptop touchpads stay off
until you [choose one](docs/CONFIG.md#other-touchpads-touchpad).

Use `settings` for [system-wide settings](docs/CONFIG.md). NixOS generates
`/etc/linux-trackpad-driver/config.toml` and adds `schema_version = 1`.
For personal settings, use Trackpad Studio or edit
`~/.config/linux-trackpad-driver/config.toml` as usual.

To update, run `nix flake update ltd` in your system flake and rebuild.
To remove the service, set `enable = false;` and rebuild.

## udev rules

```sh
sudo install -m644 udev/99-linux-trackpad-driver.rules /usr/lib/udev/rules.d/
sudo udevadm control --reload-rules
# Re-trigger for an already-plugged device (or unplug/replug):
sudo udevadm trigger --subsystem-match=hidraw --action=add
# Watch it fire:
udevadm monitor --udev --subsystem-match=hidraw
```

Rules match `ACTION=="add", SUBSYSTEM=="hidraw"` with transport-correct
identity. USB uses the physical USB parent's `ATTRS{idVendor}` /
`ATTRS{idProduct}` (`05ac` × `0265`/`0324`); both `ATTRS` keys must share
that one ancestor (systemd udev requires all parent keys to match one and
the same parent). Bluetooth uses the HID parent's kernel name, e.g.
`KERNELS=="0005:004C:0324.*"` (bus `0005` + VID:PID, uppercase), because any
USB ancestor of a BT node is the host adapter, never the trackpad — an
`ATTRS{idVendor}=="004c"` rule could never fire. They never run `ltd`
inside udev `RUN` — each match only sets `TAG+="systemd"` +
`ENV{SYSTEMD_WANTS}` for the reconnect template unit (see
`docs/RESEARCH.md` §6: long RUN blocks udev; and the systemd#37063 trap —
no `ATTRS{idVendor}` matching on `input` event nodes; none lives here).

Validate on hardware, per transport (the daemon's polling scan is only a
fallback and does not prove these rules fire):

```sh
udevadm info -a -n /dev/hidrawN | grep -E 'KERNEL|SUBSYSTEM|idVendor|idProduct'
# USB expect: parent KERNEL=="0003:05AC:0324.xxxx" plus ATTRS{idVendor}=="05ac"
#   and ATTRS{idProduct}=="0324" on ONE ancestor.
# BT expect: parent KERNEL=="0005:004C:0324.xxxx"; USB ancestors (if any) show
#   the host adapter VID, never the trackpad VID.
udevadm test "$(udevadm info -q path -n /dev/hidrawN)" 2>&1 | grep -E 'SYSTEMD_WANTS|linux-trackpad-driver-reconnect'
# expect the reconnect template instance for /dev/hidrawN on both transports.
```

Manual reconnect without replug (daemon running):

```sh
sudo systemctl start 'linux-trackpad-driver-reconnect@hidraw2.service'
# or directly:
sudo ltd reconnect /dev/hidraw2
# explicit forcing while the daemon is stopped:
sudo ltd reconnect /dev/hidraw2 -f
```

## systemd units

```sh
sudo install -m644 systemd/linux-trackpad-driver.service \
  systemd/linux-trackpad-driver-reconnect@.service /usr/lib/systemd/system/
sudo install -Dm644 config/default.toml /etc/linux-trackpad-driver/config.toml  # edit this copy; absent → built-in defaults
sudo systemctl daemon-reload
sudo systemctl enable --now linux-trackpad-driver.service
systemctl status linux-trackpad-driver.service
```

- Main unit: `Type=simple`, `Restart=on-failure`, `RuntimeDirectory=`
  creates `/run/linux-trackpad-driver` for `driver.sock` (socket source of
  truth: `src/lock.rs` `DRIVER_SOCK`; `$LTD_SOCKET` overrides for
  tests/unprivileged runs).
- Reconnect template: `Type=oneshot`, runs `ltd reconnect /dev/%I`.

## Activation contract (off means off)

The main service is the only automatic activator. Installing (never
started), or stopping it (socket absent) leaves the trackpad hardware
alone. Note: `disable` alone does not stop an already-running service; use
`stop` or `disable --now` to make the entry gate inactive:

| Path | Daemon stopped (socket absent at entry) | Daemon running (socket live at entry) |
|---|---|---|
| udev hotplug → `reconnect@` one-shot (no `-f`) | no-op, exit 0 | re-inits node |
| sleep hook / resume unit → plain `ltd resume` | no-op, exit 0 | re-verifies + re-inits on mismatch |
| `ltd reconnect /dev/hidrawN -f`, `ltd reconnect /dev/hidrawN -d`, `ltd resume -f` | runs as requested (explicit manual forcing) | runs as requested |

Background one-shots probe the live daemon socket at entry and return before any
node wait, scan, or feature-report write, so a queued unit can neither
fail on missing hardware nor touch it. The probe is entry-time only: it does
not cancel work already admitted (a daemon stop racing a waiting/rescanning
one-shot is not revoked). Packaging never triggers hardware
either: install/upgrade scriptlets only reload udev/systemd (no
`udevadm trigger`, no enable/start — same policy on Arch, Debian, and
Fedora).

Manual `udevadm trigger --action=add` above therefore only re-inits once
the service runs; with the service stopped the queued one-shots exit 0
without touching hardware — use `-f` to force while stopped.

## Config

Switching between `-git`/stable/`-bin` removes the old package first, so pacman
parks your config at `config.toml.pacsave` and installs a fresh default. Copy it
back (`sudo cp /etc/linux-trackpad-driver/config.toml.pacsave /etc/linux-trackpad-driver/config.toml`)
and restart to run the new binary (`sudo systemctl restart linux-trackpad-driver.service`).
Later edits apply live. Users can override single keys in
`~/.config/linux-trackpad-driver/config.toml`; see
[`docs/CONFIG.md`](docs/CONFIG.md#user-file).

The main unit no longer sets `LTD_CONFIG`, because that turns user files off.
An override of your own (`systemctl edit`) keeps working and keeps them off. An
old copy of the unit in `/etc/systemd/system` keeps them off too, and hides home
directories from the daemon. If you have the package, remove the copy as
`ltd doctor` shows. Otherwise remove it, install the units as above, and run
`sudo systemctl daemon-reload`,
`sudo systemctl reenable linux-trackpad-driver.service` and
`sudo systemctl restart linux-trackpad-driver.service`.

## Suspend/resume re-init

Trackpad 2 USB drops out of multitouch mode across suspend (report `0x02`
shrinks 21→8 bytes; clicks survive, motion lost until re-init — see
`docs/RESEARCH.md` §6). Two layers re-send the USB sequence from multitouch
enable; either suffices alone:

```sh
sudo install -m755 systemd/system-sleep/ltd-resume /usr/lib/systemd/system-sleep/ltd-resume
sudo install -m644 systemd/linux-trackpad-driver-resume.service /usr/lib/systemd/system/
sudo systemctl daemon-reload
# Manual re-init without sleeping (or to test the path):
sudo ltd resume
# explicit forcing while the daemon is stopped:
sudo ltd resume -f
systemctl status linux-trackpad-driver-resume.service
```

- System side (primary): the `system-sleep` hook runs `ltd resume` on the
  `post` branch of every sleep type (`suspend`, `hibernate`,
  `hybrid-sleep`, `suspend-then-hibernate`); `pre` is a no-op. The hook is
  system-side only — `user.slice` is frozen while sleep hooks run, so it
  never touches user sessions (no `--user` units, no session D-Bus).
  Sleep hooks inherit PID1's environment, not any unit's `Environment=`,
  so the hook sets and exports
  `LTD_CONFIG=/etc/linux-trackpad-driver/config.toml` (same path as the
  one-shot units) before exec to keep its `ltd resume` on the same file. Without
  this export the hook would still read the installed file via the shared
  fallback (not built-in defaults when the installed file exists). A custom
  `LTD_CONFIG` set only on the main unit does not reach the hook or the
  other units — each separately launched unit/hook needs the same override;
  there is no automatic cross-process propagation. (All commands share one
  selection: `-c`, then `$LTD_CONFIG`, then the installed file, then
  built-in defaults.) Hook
  runtime is bounded
  (~1 s node wait + backoff retries per node); failures are logged and
  swallowed, the hook always exits 0 so a driver hiccup never perturbs
  the sleep cycle.
- The [NixOS module](#nixos) uses the resume service in place of the
  `system-sleep` hook. Each of the four sleep targets pulls in the service.
  Its `After=` ordering makes `ltd resume` run once the computer wakes up.
  On systems using the hook, the service is available for manual runs and
  an optional re-init at boot.
- Daemon side (belt-and-braces): the running daemon re-verifies each known
  USB node every 30 s (`GET_FEATURE` read-back of the polling report) and
  re-inits on mismatch; newly appeared nodes get full init, vanished nodes
  emit `Detached`.
- Hotplug: the resident subscribes to kernel HID/hidraw/input events before
  its boot scan. Supported trackpad events coalesce for 100 ms; the daemon
  checks the queue every 100 ms, so ready nodes normally start reconciliation
  within 200 ms, plus bounded hardware init/attachment time. The reconnect
  helper still prepares hardware only; its success does not mean the
  resident has attached. No notification connection to the lock socket is
  required.
- Late readiness: event bursts settle for one second. Pending init/grab/source
  setup retries after 250 ms, then 500 ms, then at most 800 ms between
  attempts, for up to ten seconds after an event. A late touch or input node
  wakes discovery again. Known USB feature interfaces cannot take ownership
  ahead of If1; unknown layouts keep their existing fallback. A late actuator
  sibling updates the haptic target without re-grabbing a healthy touch
  session. Healthy sessions/siblings produce no extra attachment events or
  periodic hardware readbacks on these fast passes.
- Recovery/fallback: hardware reinitialization and session attachment are
  distinct steps — reinit (re-)sends the USB feature-report sequence to the
  device, while attachment emits `Ready` so the proxy creates virtual nodes
  and grabs input. Attachment-only retries emit `Ready` with no hardware
  reports. Failed full USB setup blocks attachment until the full
  sequence succeeds, even if polling later matches. Dead USB sessions verify
  before reattaching; Bluetooth keeps native bindings intact. Gate-off still
  inits new hardware promptly but never requests a proxy grab. Instance replacement tears down old ownership before
  initialization, including a name reused between scans. Monitor startup or
  receive failure and exhausted readiness retries are logged; the 30-second
  full scan/readback remains the fallback for missed events and later
  recovery. Idle/full verification cadence is unchanged.

No udev `change` rule is needed: resume re-enumeration already emits `add`,
which the rules above hand to the reconnect template; the hook + daemon
tick cover the no-re-enumeration case (node persists, only mode is lost).
Hook, tick, and udev interleave benignly: every path sends the same
idempotent multitouch-first sequence, so a double re-init is harmless.

## hwdb note (libinput quirks, optional)

Pressure/size ranges for correct palm/thumb classification come from
libinput quirks, not this driver. If needed per model, add a local hwdb
override (never edit `/usr/lib/udev/hwdb.d`), then:

```sh
sudo systemd-hwdb update
sudo udevadm trigger /dev/input/eventX
```

See `docs/RESEARCH.md` §3 (`AttrPressureRange`, `AttrPalmPressureThreshold`).

## Permissions (input/hidraw groups)

- The system daemon runs as root → hidraw access needs nothing extra.
- Manual/unprivileged runs need read+write on `/dev/hidraw*`. Options:
  - run with `sudo -E` (keeps `$LTD_SOCKET` override), or
  - rely on logind `uaccess` ACLs on the seat (check with
    `getfacl /dev/hidrawN`), or
  - on distros grouping hidraw under `input`, add the user:
    `sudo usermod -aG input $USER` then re-login.
- `$LTD_SOCKET` lets unprivileged runs keep the socket in user-writable
  space, e.g. `LTD_SOCKET=$XDG_RUNTIME_DIR/ltd/driver.sock ltd run`.

## Environment overrides (click proxy)

Normally unset — the daemon resolves everything itself:

- `LTD_EVDEV_NODE=/dev/input/eventN`: pin the physical evdev node for the
  grab. Without it, each hidraw node auto-resolves via the sysfs
  parentage walk, then a name+multitouch-caps scan. The name scan never
  backs a grab (untrusted: no parentage proof), so input-less feature
  interfaces stay passthrough until the touch interface attaches.
- `LTD_UINPUT_NODE=/dev/uinput`: uinput control node for the virtual
  device (default `/dev/uinput`).
- `LTD_HIDRAW_SYSFS=/path/to/class/hidraw`: override the hidraw sysfs class
  dir (default `/sys/class/hidraw`) for hermetic runs. Tests set this to an
  empty temp dir so `ltd reconnect` / `ltd resume` subprocesses never
  discover host hardware; child processes inherit it via env.
- `LTD_INPUT_SYSFS=/path/to/class/input`: the same for the input class dir
  that `[touchpad]` and `ltd doctor` search for touchpads.
