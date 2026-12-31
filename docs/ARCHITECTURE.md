# Architecture — linux-trackpad-driver

Single crate: binary `ltd` (`src/main.rs` + modules `apple_parse`, `cli`,
`clicks`, `config`, `daemon`, `discovery`, `evdev`, `evdev_generic`,
`gestures`, `hw_mock`, `init`, `lock`, `proxy`, `pump`, `reload`, `resume`,
`test_env`, `touchpad`).

## Layering

```
hidraw/evdev ──> init (always on) ──> kernel/libinput passthrough (fallback path)
                      │
                      └──> input ──> clicks ──> uinput (gated by enhanced_clicks)
                                                ▲
                                          config (enhanced_clicks=true default)
```

- `init` has zero deps on clicks/uinput (`src/init.rs` imports std + anyhow only).
- Clicks subscribes to init's device-ready events (`DeviceReadyHub` in
  `src/daemon.rs`); never drives init.
- Clicks failure mode: log, release grab, passthrough continues.
- Bluetooth bring-up is single-node, without rate tuning (`init_bluetooth` in
  `src/init.rs`).
- Init switches the trackpad to host clicks: it waits for the driver to click for
  it. With `enhanced_clicks = false` and when the daemon stops, `set_host_click`
  switches that off, or the
  trackpad could not click until it is switched off and on. A crash or `kill -9`
  skips this; `ltd reconnect <node> -d` does it by hand.
- Polling is an Apple-USB-only setting (default 110 Hz, usable 16..110):
  config values above 110 are rejected, `-p` above 110 is sent as 110 and warns;
  requests below ~16 Hz are rejected instead of rounding up.

## Touch input contract

- `TouchSource` trait (`src/apple_parse.rs`): `tier()` + `pressure_units()`
  (`Arbitrary` vs `Grams`) + `poll_frame()`; Apple MT2 reports `L2p`/`Arbitrary`,
  pressure is the raw byte at 9-byte-block offset 7 (0..=253 valid, arbitrary units).
- `TouchFrame { fingers: Vec<FingerContact>, clicks /* raw report[1], button = clicks & 1 */, timestamp_ms /* always 0 */ }`.
- The virtual Type-B stream keeps a touching contact in one slot until
  liftoff or disappearance. Hovering records and report reordering cannot
  relocate a resting contact. Each new lifetime gets a fresh tracking ID;
  continuing touches update axes without restarting the contact. This also
  applies to the emitted contacts after finger-count spoofing: pattern
  point `i` always has synthetic id `0x10 + i`. When a spoof change also
  changes the emitted count, departing contacts hand their slots and
  tracking IDs to arriving ones, so only the count difference starts or
  ends; entering or resizing a spoof lays the pattern out compactly around
  the first continuing contact, and leaving one restores the real fingers'
  own positions (hidden fingers keep their motion anchors). A single
  contact is handed over in place; an unchanged count of two or more
  starts and ends contacts as before. A real finger landing or lifting
  under an unchanged spoof does not move the emitted pattern.
- `EvdevPad` (`src/evdev_generic.rs`) is the source for generic touchpads
  (L0/L1a/L2s): Type B slots, `SYN_DROPPED` recovery from the device state, hover
  and palm contacts, and the pad's buttons in `clicks`.

## Several Apple trackpads

- `Trackpads` (`src/daemon.rs`) gives every connected trackpad its own
  `PumpManager`: proxy, pump thread, haptic worker and virtual nodes. A click,
  gesture or lost connection on one does not reach the others. A pump thread
  that panics still stops the daemon, for all of them, and systemd restarts it.
- A manager stays when its trackpad leaves and takes the next one, so there are
  never more than were in use at the same time.
- Shutdown runs on all of them at once, so its time limits do not add up.

## Non-Apple touchpads (`[touchpad]`)

MacBook trackpads are served here too; "Apple" below means the Magic Trackpads.

- `TouchpadSession` (`src/touchpad.rs`) runs next to the Apple session with its
  own proxy, pump thread and virtual nodes. The daemon loop calls its `tick`;
  with `[touchpad] device` empty that does nothing. The Apple path, its hotplug
  handling and its virtual nodes do not change.
- Selection uses sysfs. `auto` considers built-in devices only. A USB or
  Bluetooth touchpad can be selected by name. After disconnect the session
  scans again and verifies the opened node's name and input ID before grabbing.
  Bluetooth devices exposed by BlueZ through UHID are eligible. The driver's
  uinput mirrors are excluded.
- External mirrors retain the device name. A `UI_SET_PHYS` marker lets udev
  restore `ID_INPUT_TOUCHPAD_INTEGRATION=external` so libinput can distinguish
  them from built-in touchpads when the lid closes.
- MacBook trackpads (`PadInfo::is_macbook`) report no resolution, so gesture
  distances use a fixed scale, and they report fingers just above the pad, so
  a finger counts only from the touch size libinput uses for them.
- The grabbed open file is also the one that is read, because the kernel
  delivers a grabbed node's events only to it.
- The pad is taken over only while no finger or button is down, checked before
  and after the grab, so the desktop never keeps half a touch. State from
  before is discarded and read from the device.
- The virtual pointer repeats the pad's name, IDs, axis ranges, resolution and
  properties, and passes on its pressure, size and palm values unchanged.
  libinput and the desktop then apply the same internal/external handling,
  disable-while-typing, quirks and per-device settings. It is not tagged
  external like the Apple node.
- Motion smoothing and five-finger gestures are the proxy's own, with the pad's
  resolution for distances. An evdev pad sends nothing while no finger moves,
  so `MotionResampler` treats a gap as a rest, not as a late report.
- Pressure is compared in the pad's units with the user's thresholds and handed
  to the click machine as one of five levels (`Thresholds::code`), so no Apple
  threshold applies and any range fits.
- Recovery: an I/O error tears the session down (grab first) and the pad is
  looked for again every 2 s, which also covers suspend and driver reloads. A
  dead or hanging pump makes `tick` release the grab directly and stop the
  daemon. A crash or kill closes the file, which releases the grab.
- Pads whose haptics the kernel exposes (`FF_HAPTIC`, L2s) are driven by
  `src/haptic_pad.rs`: `HostHaptics` stores the press and release waveforms,
  which switches the pad's own feedback off, and `PadHaptic` plays them. It
  restores the pad when dropped, through hidraw where the kernel does not. If it
  cannot take over, the pad keeps its own clicks. After a suspend the session
  starts anew, since the pad may have been reset. Other pads with haptics keep
  driving those themselves.
- libinput takes any button of a clickpad for a press of the pad, so buttons
  from actions come from the extras node, which is then a mouse too (bus
  virtual, so it does not count as an external one). A udev rule takes the mouse
  mark off it, so left-handed mode of the mouse does not swap its buttons. The
  virtual pad sends only the pad's own press.
- The virtual Magic Trackpad is a clickpad too, and so is a laptop clickpad with
  pressure clicks, so a second finger keeps
  dragging during a click and the desktop's button areas work. There the pad's
  own press is a plain `left` click with one finger shown (`is_pad_press`).
  With more, libinput would choose the button by finger count; combos, slides
  and force presses must not turn into a right click in a corner. When another
  button goes down, the pad shows a fourth finger for one frame, or libinput
  could take the same touch for a tap. While several fingers hold such a button,
  the pad shows one contact that moves along with one of them (`ButtonDrag`),
  after a rest of 1.5 mm. So they drag, as on a pressed clickpad, and do not
  scroll. Another finger takes over when it moves and the followed one rests.
  The contact starts where that finger is, so its stroke has room; when another
  stroke would run out, it goes to the finger. A report in which a finger
  lands or lifts moves nothing: the trackpad shows fingers close together as one
  contact, which jumps when they part.

## Click state machine (spec)

- Per-finger pressure vs `sensitivity` (press) / `sensitivity - margin` (release hysteresis).
  A click of several fingers ends when the strongest of them lets go. While they
  press as hard together as when it began, that is only at
  `sensitivity - 2 * margin`. Otherwise pressure that moves from one finger to
  another would end the click and start a second one.
- Timed debounce holds a first-level-only release until 30 ms after its press;
  a force pressure dip holds until 30 ms after the last force-held report.
  Idle polls finish these observed releases before pending combo presses,
  even when no further HID report arrives. Idle time preserves contacts still
  held in the last report and never retries or creates press/force/slide edges.
- Finger-count at press edge selects action `click_1..=click_5`
  (`left/right/middle/none/empty`/key-combo).
- `force_offset > 0` arms second level at `sensitivity + force_offset`
  with `force_1..=force_5`, optional `force_haptic` override.
- Force releases at `sensitivity + force_offset - margin` (saturating);
  since that is ≥ the first release, force always drops at or before the
  first level. First and force latches are independent and coexist (both key
  sets held; a code held by both stays down until both release); a drop below
  the first release clears both. Disabling mid-hold clears force (proxy releases).
- The force release pulse plays when the force latch ends. With
  `single_release_haptic` a full liftoff less than `single_release_ms` later (or
  in the same report) plays no second pulse; a later one plays the first-level
  pulse. With `release_mode = "all"` the end of the force latch also releases
  the click on the wire. Its latch stays until the pressure drops below the
  first release, so the rest of the press cannot click again.
- One fresh edge per frame from idle (old `Released` admits `Pressed` only):
  a deep jump latches first this report, force follows next report while held
  deep; an already-latched first level takes the force edge immediately.
- `haptic` 0..=255 output strength; `quiet_click` selects soft waveform.
- `speed` scales pointer motion only in proxy path; never touches init.
- `output_rate_hz` schedules interpolated touch positions on the pump's
  monotonic clock after speed scaling; all contacts share one clock. The
  click state machine still consumes physical reports. For `"auto"`, the
  daemon loop reads monitor refresh rates (`src/display.rs`) when a touch
  asks for them, never the pump thread. See [pointer output
  cadence](CONFIG.md#pointer-output-cadence).

## Five-finger gestures (spec)

- `src/gestures.rs` is pure recognition over raw reports; the proxy presses
  the action and shapes the wire. With nothing bound in `[gesture]` it is inert.
- One touch, from first finger down to all fingers up, yields at most one
  gesture. The fifth finger must land within 250 ms of the first, which makes
  the touch a candidate.
- Tap: all fingers up within `tap_time_ms` of the fifth landing, at most 150 ms
  from first to last lift, no finger moved over 5 mm.
- Pinch: the fingers' average distance from their center changes by
  `pinch_distance_mm` within 1 s of the fifth landing. Fires at that point,
  unless their center moved more than twice that far: then it was a swipe.
- A candidate becomes an ordinary touch on a press mapped to anything but
  `none`, a sixth or replacement finger, all five fingers moving 3 mm in one
  direction, or when no bound gesture can still match. It cannot become a
  gesture again before all fingers are up.
- Precedence: a press that lands before the gesture completes wins; the gesture
  wins over `slide_5` and `[spoof]`, which wait while a candidate is undecided.
- Wire: a candidate shows its real contacts resting where they were, so
  consumers get no motion to act on and never see a spoofed short touch.
  Motion resumes from there if it was no gesture. After a pinch this lasts
  until all fingers are up, and presses and slides stay off.
- The action is pressed, held 30 ms and released, silent like a slide. Until it
  is up the click machine sees no contacts, so its keys never overlap others.
- Limits are checked on reports only; idle time fires nothing. Teardown
  (detach, suspend, shutdown, output failure) releases the action's keys, and a
  new session waits for a report without fingers first, so a touch already on
  the pad is never a gesture.

## Config schema (v1 sectioned)

Device tiers: L0 basic no-pressure (pointer `speed` + finger-count remapping);
L1 pressure no host buzz (+`click`/`force`); L2 pressure+host buzz all
active (Apple proprietary today, ChromeOS standard planned). Apple Magic
Trackpad 2 implemented, plus generic L0/L1/L2s touchpads through `[touchpad]`.
`[device]` independent of
`enhanced_clicks`; `[pointer]`/`[click]`/`[haptics]`/`[force]`/`[slide]`/
`[gesture]`/`[spoof]`/`[touchpad]` require `enhanced_clicks=true` (unsupported stay
saved+inactive).
Omitted keys fall back to defaults; device-specific pressure values, not
portable. Unknown keys error. Saved changes apply live (below).

```toml
schema_version = 1
log_level = "info"        # debug|info|warn|error
enhanced_clicks = true    # opt-in gate for entire clicks pipeline
[device]
polling_rate = 110        # Apple USB only, 16..110
[pointer]
speed = 100               # 1..1000
output_rate_hz = "auto"   # 0 = off, 60..500 = fixed touch output cadence
[click]
sensitivity = 30          # 1..255, firmer alt 64
margin = 5                # 0..255
click_1 = "left"          # left|right|middle|back|forward|none|empty|keys
click_2 = "right"         # (+ per-binding stagger_ms objects)
click_3 = "middle"
click_4 = "none"
click_5 = "none"
[haptics]
haptic = 2                # 0..255, 0 = silent
quiet_click = true
# force_haptic omit = inherit haptic
force_quiet_click = false
single_release_haptic = true  # one pulse for a quick lift off force; false = always two
single_release_ms = 150   # 50..1000, how quick
[force]
force_offset = 0          # 0 disables; e.g. 130 -> 160 with sensitivity 30
force_1 = "none"          # force_1..5 + transition_mode + combo_stagger_ms
transition_mode = "cut"   # continuous|cut, overridable in [force.transitions]
release_mode = "step"     # step|all
combo_stagger_ms = 50     # 0..500
[slide]
slide_1 = "none"          # slide_1..5, e.g. slide_5 super+left
[gesture]
tap_5 = "none"            # also pinch_in_5, pinch_out_5
tap_time_ms = 300         # 100..1000
pinch_distance_mm = 4     # 3..30
[spoof]
actions_follow_spoof = false  # FIRST under [spoof]
# [spoof.slide]/[spoof.click]/[spoof.force] sparse: omitted = real,
# 0 = passthrough, 1..5 = virtual; wire always virtual
[touchpad]                # selected touchpad, off by default
device = ""               # "auto" or the name from `ltd doctor`
press_pressure = 0        # pad's own units; 0 = physical click only
release_pressure = 0
force_pressure = 0
haptic_strength = 90      # percent, L2s pads only
```

Strict v1: `schema_version = 1` required, `deny_unknown_fields` everywhere
incl. nested, unknown version errors.

## Live configuration (`src/reload.rs`)

```
system file ──reader thread──┐
                             ├─> Reloader (wakes main loop) ──> apply between gestures
user file ────reader thread──┘        ▲
                          active uid from logind's seat0 state
```

- Selected system file, then the active `seat0` user's file on top, merged as
  TOML tables before the usual strict parse: there is no list of keys to keep
  up to date. `[device]` in a user file is dropped, so the one-shots, which
  read only the system file, agree with the daemon on the polling rate.
- inotify on the file's directory (and that of a link's target) ends the wait on
  a finished save; a re-read every second covers what it cannot see, such as
  saves by another computer on a network home. Content counts once two reads 20 ms apart agree. A hung home
  blocks only its own reader thread.
- logind's seat file is watched the same way. After a change of active user, the
  next user's file gets 250 ms to arrive before the system settings apply alone;
  the previous user's settings never outlast that.
- A file is valid or not as a whole, since keys are also checked against each
  other. An invalid one keeps its own last good content, which is what makes
  editors that save during typing harmless.
  A user file is checked combined with the system file. If a new system file
  stops fitting it, the system settings apply alone until both fit again.
- `Config` holds the settings of all trackpads. `Config::for_trackpad` resolves
  one trackpad's from the unmerged files, because a user's shared key outranks a
  system `[[trackpad]]` section. It runs on attach and on every change, and
  `ClickProxy` only ever sees the result.
- Every trackpad and the selected touchpad change on their own, each when idle,
  and only if their own settings changed.
  `Trackpads::cfg` is what later trackpads start with. `TouchpadSession` takes
  its pad over again only when `[touchpad]` changed.
- `ClickProxy::reconfigure` accepts new settings only while no contact, latch,
  held key or staged press exists; the main loop retries until then. Turning
  `enhanced_clicks` off tears the session down, turning it on runs the
  normal attach reconciliation, once no finger or button is down on the kernel
  device. Every grab is refused, and retried, while a physical button is held:
  the compositor would never see its release.

## Control socket (`src/control.rs`, [CONTROL.md](CONTROL.md))

- One thread serves every client with `poll(2)`. The daemon loop only hands it
  the active user, the system file and, while someone is subscribed, the state
  every 250 ms. A client that does not read its answers gets no new ones, and
  nothing piles up.
- `src/schema.rs` describes every setting for apps. `Config` still decides what
  is valid; tests compare both on every limit, and defaults come from
  `config/default.toml`.
- `src/control/state.rs` is what an app is told about a trackpad.
- `src/control/live.rs`: while an app watches, the input threads put touches into
  a bounded channel without ever waiting, and the socket thread sends what
  changed. Nothing is sampled otherwise, or with the screen locked.
- Tried settings are a table that `Reloader` uses in place of the user file's.
  The daemon loop ends them by the clock, so neither an app nor the socket thread
  can keep them.

## Daemon CLI

- `ltd run [-c config]` — init loop + optional clicks pipeline.
- `ltd reconnect <hidraw-dev> [-f] [-p Hz] [-d]` — udev entry; idempotent.
  Activation contract: without a live daemon socket and without `-f`/`-d`
  it leaves the hardware alone (exit 0), so installed-but-stopped (socket
  absent) is off (`disable` alone does not stop a running service);
  `-f` forces init, `-d` disengages (explicit manual forms).
- `ltd resume [-f] [-p Hz] [-c config]` — re-run init after suspend (also via
  sleep hook). Plain `resume` without a live daemon is an inactive no-op;
  `-f` forces re-init while the daemon is stopped.
- `ltd doctor [-c config]` — ordinary-user, read-only checklist: device metadata,
  on-disk config validation, and listening stream socket metadata from
  `/proc/net/unix` in the caller's network namespace (no socket connection).
  All commands share one selection (`-c`, nonempty `$LTD_CONFIG`, installed
  `/etc/linux-trackpad-driver/config.toml`, built-in defaults) and report
  the selected source; doctor also checks the per-user file.
- Single-instance lock via `/run/linux-trackpad-driver/driver.sock`
  (`$LTD_SOCKET` overrides for tests/unprivileged runs).

## Udev / systemd / suspend

- udev: `ACTION=="add", SUBSYSTEM=="hidraw"`, VID:PID-gated
  (`05ac`/`004c` × `0265`/`0324`), requests `linux-trackpad-driver-reconnect@%k.service`
  via `SYSTEMD_WANTS` (the service runs `reconnect /dev/%I`). No bind/unbind tricks.
- systemd: `Type=simple`, `Restart=on-failure`, `RuntimeDirectory=`.
- suspend/resume: re-run init sequence on resume (USB restarts from multitouch
  enable — report `0x02` shrinks 21→8 bytes across power transitions);
  clicks pipeline re-attaches, never reorders init.
