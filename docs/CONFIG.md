# Configuration reference

Source truth: `src/config.rs` (`Config`, `DeviceConfig`, `PointerConfig`,
`ClickConfig`, `HapticsConfig`, `ForceConfig`, `SlideConfig`, `GestureConfig`, `SpoofConfig`,
`TouchpadConfig`, `TrackpadSection`,
`Config::validate`, `parse_click_action`), `src/clicks.rs` (thresholds, force
level), `src/init.rs` (`polling_report`), `src/reload.rs` (user file, live
changes), `src/proxy.rs` (`ProxySettings`, per-frame `&Config`).
Shipped defaults: `config/default.toml` (= `Config::default()`).

Device tiers: L0 basic no-pressure (pointer `speed`, gestures, `slide`, finger-count remapping);
L1 pressure no host buzz (+`click`/`force`); L2 pressure+host buzz all
active (Apple proprietary today, ChromeOS standard planned). Implemented: Apple
Magic Trackpad 2, and generic L0/L1/L2s touchpads through `[touchpad]` (see
[Other touchpads](#other-touchpads-touchpad)).

## Loading

- Explicit `-c <path>` wins, else `$LTD_CONFIG`, else the installed
  `/etc/linux-trackpad-driver/config.toml`, else built-in defaults
  (shared `select_config_source_with_installed`; every command reports the
  selected source; a missing env/installed file falls back to defaults, a
  missing explicit `-c` file errors).
- When the installed file (or the defaults) is selected, the daemon layers the
  active user's file on top, key by key: see [User file](#user-file). `-c` and
  `$LTD_CONFIG` select exactly one file and turn user files off.
- `schema_version = 1` is required; unknown `schema_version` fails.
- Omitted keys take their defaults; omitted tables fall back wholesale.
  **Unknown keys are rejected at every level** (`deny_unknown_fields` —
  usually a typo, e.g. `[click]` `sensitivty`).
- Present-but-invalid values fail load with the key + accepted range named.
- Device-specific pressure values, not portable.

## User file

`~/.config/linux-trackpad-driver/config.toml` overrides the system file for one
user. It uses the same schema (including `schema_version = 1`) and only needs
the keys you want to change:

```toml
schema_version = 1
[pointer]
speed = 140
[click]
click_3 = "super+left"
```

- **Whose file applies:** the file of the user who is active on `seat0`, as
  tracked by logind. The rest get the system file: nobody logged in, the login
  screen, a text console without a login, SSH-only sessions, and root. With
  several users logged in, only the one on screen counts; switching users
  switches the settings, and logging out drops them. A locked screen still
  belongs to its user. Without logind (or elogind) only the system file is used.
- The path is fixed: the daemon cannot see your `$XDG_CONFIG_HOME`.
- **Per key:** a key you set wins, everything else comes from the system file.
  An action such as `{ action = "...", stagger_ms = 50 }` is one key and is
  replaced as a whole; `[spoof.*]` rows are separate keys (`0` undoes a system
  row). A key can be changed but not removed; to undo a system `force_haptic`,
  set it to `"click"`.
- **`[device]` is ignored** (with a warning): the polling rate configures the
  hardware for everyone, and the hotplug and resume helpers only read the
  system file.
- The daemon opens the file with your permissions, so symlinks work if you can
  read the target. It must be a regular file of at most 64 KiB.

`ltd doctor`, run as yourself, checks your file and says whether it is in use.

## Settings for one trackpad (`[[trackpad]]`)

With several trackpads, a `[[trackpad]]` section changes settings for one of
them. Whatever it does not set comes from the shared settings:

```toml
schema_version = 1
[pointer]
speed = 120

[[trackpad]]
id = ["CC2EXAMPLE123", "aa:bb:cc:00:11:22"]
[trackpad.pointer]
speed = 80
[trackpad.click]
click_3 = "super+left"

[[trackpad]]
id = "Example Touchpad"
pointer.speed = 150
```

- **`id`** is one string or a list of them, as `ltd doctor` prints them for each
  connected trackpad: its hardware id (USB serial number or Bluetooth address)
  or its name. Upper and lower case do not matter. The same Magic Trackpad has a
  different hardware id on USB and on Bluetooth, so list both. Built-in
  touchpads only have a name. A name applies to every trackpad that has it.
- **Allowed inside:** `pointer`, `click`, `haptics`, `force`, `slide`, `gesture`
  and `spoof`. The other keys are for the whole driver, and an unknown key or a
  wrong value rejects the file, as anywhere else.
- **Which section wins:** in one file, a match by hardware id beats a match by
  name; otherwise the later section wins. Both apply, key by key.
- **System and user file:** the user file wins, even with a shared setting over
  a system section. From weakest to strongest: system shared, system section,
  user shared, user section.
- A section for a trackpad that is not connected is fine. It applies when the
  trackpad appears. Saving a change touches only the trackpads it affects.
- A section does not opt a touchpad in;
  [`[touchpad]`](#other-touchpads-touchpad) does.

Serial numbers and Bluetooth addresses identify your hardware, and a trackpad's
name may contain yours. Remove them before you post your file or the output of
`ltd doctor`.

## Live changes

Saving the system file, your own file, or the file given with `-c` or
`$LTD_CONFIG` applies the change at once, normally in under a tenth of a second.
One made by another computer, on a network home, can take a second. **No key
needs a restart.**

- A change waits until the trackpad is untouched, so a held click, force, slide
  or spoof ends with the settings it started with. With several trackpads, each
  changes as soon as it is free.
- `enhanced_clicks` attaches or releases the virtual trackpad live.
- A change in `[touchpad]` takes the touchpad over again, so the desktop sees it
  disconnect and reconnect once. Other settings change without that.
- `[device] polling_rate` (system file) re-initializes USB trackpads that report
  a different rate; firmware that does not report its rate picks the new one up
  when it is next plugged in or the service restarts. Values below 16 are
  applied but fail USB initialization; `ltd doctor` reports them.
- An invalid or unreadable file changes nothing: the daemon keeps the settings
  in use, logs one line, and applies the next valid save. For a user file the
  log names only the line number; `ltd doctor` shows the details.
- Your file is checked together with the system file, so you can change one of
  several keys that depend on each other, such as a single `[touchpad]` pressure.
- A file counts as a whole. If one key is wrong, none of that save applies. If
  the file is already invalid when its user logs in or switches in, that user
  gets the system settings until it is fixed.
- **Editors that save while you type** (VS Code's `files.autoSave`) are fine: an
  unfinished line is invalid, so nothing changes until it is complete. An
  unfinished number can be valid, though: on the way to `speed = 150` the pointer
  may briefly run at `1` or `15`, until the next save.
- Deleting your file returns to the system file; deleting the system file
  returns to the defaults. A deleted `-c` file keeps the settings in use.
- A service that starts with an invalid system file leaves the trackpad native,
  and starts working when the file is fixed. With `-c` it exits instead.
- A new `-c` path or a changed environment does need a restart.

## Key reference

| key | type | range | default | requires | effect |
| --- | --- | --- | --- | --- | --- |
| `schema_version` | integer | `1` | `1` | always | File schema version. Missing or unknown fails. |
| `log_level` | string enum | `debug\|info\|warn\|error` | `"info"` | always | Logging filter. |
| `enhanced_clicks` | bool | `true\|false` | `true` | always | Opt-in gate for the entire clicks pipeline (see Gate semantics). |
| `device` | table | — | — | always | USB device tuning (independent of `enhanced_clicks`). |
| `device.polling_rate` | integer (Hz) | `1..=110` syntax, `16..=110` usable for USB | `110` | always | Requested Apple USB polling rate. Syntax accepts `1..=110`; values `> 110` rejected. `< 16` passes syntax but fails USB init and doctor via one shared gate (`init::check_usb_polling_usable` — doctor via `init::validate_config_for_usb`, startup via `daemon::validate_polling_rate` / `init::polling_report`); runtime `-p` overrides above 110 are clamped. The trackpad rounds the time between reports down to a step of 0.125 ms, so 110 gives about 110.4 reports per second. Ignored on Bluetooth, where a faster rate makes motion [less even](RESEARCH.md#report-rate-measured-2026-12-25). |
| `pointer` | table | — | — | `enhanced_clicks` | Pointer tuning. |
| `pointer.speed` | integer (percent) | `1..=1000` | `100` | `enhanced_clicks` | Pointer speed percent (`100` = 1:1). Software delta scaling in the proxy path only, applied exactly once. |
| `pointer.output_rate_hz` | `"auto"` or integer (Hz) | `"auto"`, `0` or `60..=500` | `"auto"` | `enhanced_clicks` | Target cadence for interpolated touch positions on USB or Bluetooth. `"auto"` follows the fastest monitor (see [Pointer output cadence](#pointer-output-cadence)). `0` emits positions directly from physical reports. |
| `click` | table | — | — | `enhanced_clicks` | Press thresholds + standard maps. |
| `click.sensitivity` | integer | `1..=255` | `30` | `enhanced_clicks` | Press pressure threshold (Apple nominal `0..=253`). **Lower = more sensitive.** Firmer alt `64`. Touch presence itself is separate (device flag OR pressure `> 10`). |
| `click.margin` | integer | `0..=255` | `5` | `enhanced_clicks` | Release hysteresis: release at `sensitivity - margin`, saturating at 0. |
| `click.click_1` | string or action object | see Action values | `"left"` | `enhanced_clicks` | 1-finger press action. |
| `click.click_2` | string or action object | see Action values | `"right"` | `enhanced_clicks` | 2-finger press action. |
| `click.click_3` | string or action object | see Action values | `"middle"` | `enhanced_clicks` | 3-finger press action. |
| `click.click_4` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 4-finger press action. |
| `click.click_5` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 5-finger press action. |
| `haptics` | table | — | — | `enhanced_clicks` | Haptic output tuning. |
| `haptics.haptic` | integer | `0..=255` | `2` | `enhanced_clicks` | Haptic output strength. `0` = silent. Actuator pressure byte = `sensitivity`, intensity = `haptic`. |
| `haptics.quiet_click` | bool | `true\|false` | `true` | `enhanced_clicks` | Soft haptic waveform for the standard level. |
| `haptics.force_haptic` | integer or `"click"` | `0..=255` or `"click"` | `"click"` | `enhanced_clicks` | Force-level haptic override. `"click"` = same as `haptic` (`effective_force_haptic`). |
| `haptics.force_quiet_click` | bool | `true\|false` | `false` | `enhanced_clicks` | Soft waveform for the force level. |
| `haptics.single_release_haptic` | bool | `true\|false` | `true` | `enhanced_clicks` | Lifting off a force press in one go plays one release pulse, when the force action ends. If you ease off and stay at the click level for `single_release_ms` or more, the end of the click plays its own pulse too, as on macOS. `false` always plays both. `force.release_mode = "all"` always plays one. |
| `haptics.single_release_ms` | integer (ms) | `50..=1000` | `150` | `enhanced_clicks` | How long after the force action ends a lift still counts as one go. Only with `single_release_haptic`. |
| `force` | table | — | — | `enhanced_clicks` | Second pressure level. |
| `force.force_offset` | integer | `0..=255` | `0` | `enhanced_clicks` | Second-level offset: force fires at `sensitivity + force_offset`. `0` **disables** the force level. Keep `sensitivity + force_offset <= 253`. Example `130` with `30` fires at `160`. |
| `force.direct_rise` | integer | `0..=255` | `0` | `enhanced_clicks` | **Experimental: may change or go away.** Straight to the force click: how much a press has to speed up when it gets to `sensitivity` to not click first. A click rises evenly, a force click ever faster. Counted as half of the change in speed (pressure per 100 ms), plus the pressure past `sensitivity`. If the press then gets to `sensitivity + direct_offset`, only the force action starts, and no click comes back when it ends. If it slows down before, the click starts then, mostly 10 to 35 ms later. The next press within 400 ms of a click always clicks at once, for double clicks. `0` = always click first. Try `15`, which is also what the switch in Trackpad Studio sets. Magic Trackpads only, and only for finger counts with a force action. |
| `force.direct_offset` | integer | `1..=255` | `40` | `enhanced_clicks` | **Experimental**, only with `direct_rise`. How deep such a press has to go for the force action, above `sensitivity`. Not more than `force_offset`. |
| `force.force_1` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 1-finger force-level action. |
| `force.force_2` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 2-finger force-level action. |
| `force.force_3` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 3-finger force-level action. |
| `force.force_4` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 4-finger force-level action. |
| `force.force_5` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 5-finger force-level action. |
| `force.transition_mode` | string enum | `continuous\|cut` | `"cut"` | `enhanced_clicks` | Force-edge behavior over an active click. `continuous`: force keys join held click keys. `cut` (default): release click keys first, then press force keys. They stay released when the force press ends. |
| `force.transitions.1` through `force.transitions.5` | string enum | `default\|continuous\|cut` | `"default"` | `enhanced_clicks` | Override the transition for the selected `force_N` action. Omit the row or use `"default"` to follow `force.transition_mode`. Set `"default"` explicitly to reset an override from a lower config layer. |
| `force.release_mode` | string enum | `step\|all` | `"step"` | `enhanced_clicks` | What easing off a force press does. `step` (default): back to the held click, for example to keep dragging. With `cut` that click already ended, so nothing is held then. `all`: ends the click too, with one release pulse; all fingers must ease off before the next click. |
| `force.combo_stagger_ms` | integer (ms) | `0..=500` | `50` | `enhanced_clicks` | Fallback gap for fresh mixed slides, gestures and cut-force fresh presses when the selected binding omits `stagger_ms`. |
| `slide` | table | — | — | `enhanced_clicks` | Touch-but-not-pressed maps. |
| `slide.slide_1` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 1-finger slide action (contact present, every pressure at/below `sensitivity - margin`). Fires/holds while sliding; silent (never pulses). |
| `slide.slide_2` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 2-finger slide action (same handoff/release semantics). |
| `slide.slide_3` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 3-finger slide action (same handoff/release semantics). |
| `slide.slide_4` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 4-finger slide action (same handoff/release semantics). |
| `slide.slide_5` | string or action object | see Action values | `"none"` | `enhanced_clicks` | 5-finger slide action (same handoff/release semantics). |
| `gesture` | table | — | — | `enhanced_clicks` | Five-finger gestures (see Five-finger gestures). |
| `gesture.tap_5` | string or action object | see Action values | `"none"` | `enhanced_clicks` | Five fingers touch and lift. |
| `gesture.pinch_in_5` | string or action object | see Action values | `"none"` | `enhanced_clicks` | Five fingers move together. |
| `gesture.pinch_out_5` | string or action object | see Action values | `"none"` | `enhanced_clicks` | Five fingers spread apart. |
| `gesture.tap_time_ms` | integer (ms) | `100..=1000` | `300` | `enhanced_clicks` | Longest tap, from the fifth finger landing to the last one lifting. Raise if taps are missed. |
| `gesture.pinch_distance_mm` | integer (mm) | `3..=30` | `4` | `enhanced_clicks` | Pinch travel: change of the fingers' average distance from their common center. **Lower = more sensitive.** |
| `spoof` | table | — | empty (= all passthrough) | `enhanced_clicks` | Finger-count spoofing (what the computer sees). TOML-safe: `actions_follow_spoof` first, then sparse subtables. |
| `spoof.actions_follow_spoof` | bool | `true\|false` | `false` | `enhanced_clicks` | Action-selection source. `false` (recommended): actions use the real count while the wire always reports the virtual count. `true` (advanced): selection uses the virtual count too. |
| `spoof.slide` | map `1..=5 → 0..=5` (`0` = passthrough) | real → virtual count | empty | `enhanced_clicks` | Virtual count while sliding. Omitted = real. |
| `spoof.click` | map `1..=5 → 0..=5` (`0` = passthrough) | real → virtual count | empty | `enhanced_clicks` | Virtual count under a standard press. Omitted = real. |
| `spoof.force` | map `1..=5 → 0..=5` (`0` = passthrough) | real → virtual count | empty | `enhanced_clicks` | Virtual count while the force level holds. Omitted = real. |
| `touchpad` | table | — | — | `enhanced_clicks` | Select one built-in or external touchpad. Does not affect Magic Trackpad 2 devices. |
| `touchpad.device` | string | `""`, `"auto"` or a device name | `""` | `enhanced_clicks` | `""` = off. `"auto"` = the only supported built-in touchpad. For an external pad, use the exact name from `ltd doctor`. |
| `touchpad.press_pressure` | integer | `0`, or the pad's own range | `0` | `touchpad.device` | Pressure that counts as a click, in the pad's units. `0` = off: the physical click is used, or on L2s pads a default force of 130 grams. |
| `touchpad.release_pressure` | integer | `1` to below `press_pressure` | `0` | `touchpad.press_pressure` | A click ends at or below this pressure. |
| `touchpad.force_pressure` | integer | `0`, or above `press_pressure` | `0` | `touchpad.press_pressure` | Pressure of the force level. `0` = off. It ends as far below its threshold as a click does, but not below `press_pressure`. |
| `touchpad.haptic_strength` | integer | `0..=100` | `90` | `touchpad.device` | Click feedback in percent, on L2s pads only. `0` = none. |
| `trackpad` | list of tables | — | none | `enhanced_clicks` | Settings for single trackpads (see [Settings for one trackpad](#settings-for-one-trackpad-trackpad)). |
| `trackpad.id` | string or list of strings | hardware id or name | required | — | The trackpads the section is about, as `ltd doctor` prints them. |

For a silent five-finger window drag, use `slide_5 = "super+left"` under
`[slide]`, `[spoof.slide]` with `5 = 1`, `[spoof] actions_follow_spoof = false`,
`click_5 = "none"` under `[click]`, and `force_5 = "none"` under `[force]`.

## Five-finger gestures

```toml
schema_version = 1
[gesture]
tap_5 = "ctrl+w"
pinch_in_5 = "alt+f4"
pinch_out_5 = { action = "super+up", stagger_ms = 0 }
```

The driver recognizes these itself, so they work without compositor or
libinput support. The action is pressed and released once per gesture, without
haptic feedback. All fingers must lift before the next gesture.

- **Presses win.** Pressing hard enough for a `click_5` or `force_5` that maps
  any action cancels the gesture. So does any mapped press with fewer
  fingers while they are still landing. A press mapped to `none` does not.
- **Gestures win over `slide_5` and `[spoof]`.** While five fingers may still
  be a bound gesture, the slide action and spoofed count wait, and the desktop
  sees five resting fingers. They start once all five fingers move about 3 mm
  in one direction, when a pinch that far moves the whole hand more than twice as
  much, up to 150 ms after the first finger lifts, or after resting
  past the time limit (`tap_time_ms`, or 1 second if a pinch is bound).
- **After a pinch**, nothing else happens until all fingers are up.
- Maps for fewer fingers are not delayed: a `slide_3` can still start briefly
  while five fingers land one after another.
- With all three set to `none`, five-finger touches behave as if this table did
  not exist.

## Gate semantics (`enhanced_clicks`)

- `false`: device works via init alone — plain kernel/libinput passthrough,
  and the trackpad clicks by itself.
  The proxy still subscribes but short-circuits to passthrough; all `[pointer]` /
  `[click]` / `[haptics]` / `[force]` / `[slide]` / `[gesture]` / `[spoof]` / `[touchpad]` tuning is parsed
  but **not acted on**. `[device]` still acts.
- `true` (default): proxy grabs the physical node once the pump is ready and
  emits the click/button/key pipeline. Grab failure degrades to passthrough
  with a log.
- Symptom of gate-off: custom `[click]` `click_2 = "ctrl+c"` does nothing, no
  haptic fires, pointer still moves fine. Fix: set `enhanced_clicks = true`.

## Pointer output cadence

The trackpad does not report in step with the monitor. With 100 reports per
second on a 60 Hz monitor, some frames show one new report and some show two,
and a faster monitor shows some frames without any. `[pointer].output_rate_hz`
evens this out with positions between reports, for the pointer, scrolling and
gestures:

- `"auto"` (default): output runs at twice the refresh rate of the fastest
  active monitor, up to 500 Hz: 120 Hz on a 60 Hz monitor. The driver cannot
  lock output to the monitor's frames; doubling the rate keeps each frame's
  position recent. The trackpad's own rate makes no difference, so motion stays
  even when slow movement brings fewer reports. The monitor's rate is
  read again when a touch starts, at most every 5 seconds, and applies from a
  following touch, so monitor changes need no restart. If it cannot be read,
  interpolation stays off.
- `0`: always off. Positions pass through without the added delay, which is
  about one report: 10 ms at 100 Hz.
- `60..=500`: always this rate.

`[device].polling_rate` is separate and continues to request the physical USB
report rate. The log shows the rate `"auto"` picks (`automatic output rate`).

The proxy scales each measured position with `pointer.speed`, then interpolates
between those positions. The delay is the average of the last eight usable
host-arrival intervals for Apple trackpads, and the longest for other touchpads,
whose reports come less regularly. It shrinks gradually after a late report. The
proxy skips missed ticks and stops
scheduling once the last motion has been emitted. The curve reaches every
measured segment endpoint and uses linear interpolation on starts, sudden stops,
and turns of more than a right angle. A sample gap over 75 ms starts a fresh trajectory.
Bluetooth reports arriving in a burst can have closer host timestamps than
their hardware sample times.

All touches, including remapped finger counts, share one clock and move
together. When a finger lands or lifts, every touch first reaches its last
measured position. A click acts where the cursor is shown. Pressure actions and
haptics still use the physical reports and existing action timers. The
compositor still handles pointer acceleration, tap recognition, scrolling, and
gestures on the virtual touchpad. Actual event spacing depends on OS scheduling
and coordinate changes.

Credit to Infinality, creator of amt-raw, for the delayed interpolation design.
[amt-raw technical notes](https://github.com/Infinality/amt-raw/blob/main/docs/TECHNICAL.md#preferred-pointer-resampling-delayed-interpolation)

## Other touchpads (`[touchpad]`)

The driver can handle one built-in, USB or Bluetooth touchpad alongside any
Magic Trackpad 2 devices. This is off by default. External support is experimental
and has only been tested with simulated devices.

1. Run `ltd doctor`. It lists the touchpads it found, their tier, and why any
   of them is not supported. It does not open the touchpad, so the finger slots
   and the pressure range are checked only when the service takes the touchpad over: look at
   `journalctl -u linux-trackpad-driver` if nothing changes.
2. Set `device` to the exact name from `ltd doctor`. For example, replace
   `"USB Touchpad"` below with your device name. Use `"auto"` only for a
   single supported built-in pad (including a MacBook's USB trackpad).

```toml
schema_version = 1
[pointer]
speed = 120
[spoof.slide]
3 = 4                    # three resting fingers look like four
[touchpad]
device = "USB Touchpad"
```

The driver looks for the selected name every two seconds while disconnected.
If a scan finds two pads with that name, it waits rather than guessing.
If switching between USB and Bluetooth changes the name, update `device`.
The original AA-powered Magic Trackpad can only use this generic path if Linux
reports compatible multitouch slots and buttons. It has not been tested.

What works:

| Setting | L0 (no pressure) | L1 (pressure), no thresholds set | L1 with `press_pressure` |
| --- | --- | --- | --- |
| `[pointer] speed`, `output_rate_hz` | yes | yes | yes |
| `[gesture]` | if the pad tracks five fingers | same | same |
| `[spoof.slide]` | yes | yes | yes |
| `[spoof.click]` | while the pad is physically clicked | same | while a pressure click holds |
| physical click | passed through, or your `click_N` | same | see below |
| `[slide]` | yes, until the pad is physically clicked | same | yes, until a pressure click |
| `[click] click_1..5` | on a physical click, see below | same | yes |
| `[force]` actions, `[spoof.force]` | inactive | inactive | with `force_pressure` |
| `[click] sensitivity`, `margin`, `[force] force_offset` | never used (Apple units) | same | same |
| `[haptics]`, `[device]` | inactive | inactive | inactive |

**L2s (pressure and driver haptics)**, as in Chromebooks: everything in the last
column works, and `haptic_strength` sets how strong clicks feel. Clicks need no
pressure settings. The force level does: set `force_pressure`, with
`press_pressure` and `release_pressure`. See below.

`[pointer]`, `[click]`, `[slide]`, `[force]`, `[gesture]` and `[spoof]` are shared with an
Apple trackpad if you use both. Tap to click, natural scrolling and similar
desktop settings keep working, because the virtual touchpad has the same name,
IDs, size and properties as the real one.

**Size.** Distances such as `pinch_distance_mm` are real millimeters: the
kernel reports how many units of each axis make one millimeter. A pad that does
not report it is taken to be 69 x 50 mm, as libinput does, and the log says so;
for MacBook trackpads the driver knows the scale.
If pinches need too much or too little travel on such a pad, change
`pinch_distance_mm`. A physical click during a five-finger touch cancels the
gesture.

**Physical clicks.** On a pad you press down, a `click_N` that differs from its
default runs when you click with that many fingers. The defaults (left, right,
middle) leave the click to the desktop, which also knows button areas and its
own finger counts. Pads with separate buttons pass those on unchanged.

**Pads with haptics the driver controls (L2s).** `ltd doctor` shows the tier.
They need Linux 6.18 or newer, or Asahi's kernel on Apple silicon. The driver
switches the pad's own feedback off and plays a click exactly when it counts
one, for force levels too. A click takes 130 grams and ends below 105, the
defaults of ChromeOS; set `press_pressure` and `release_pressure` to change
that. Feedback is `haptic_strength` percent, 90 by default, and softer on
release. From `[haptics]` only `single_release_haptic` and `single_release_ms` apply. This has been
tested with a simulated pad only.

When the service stops, the pad gives its own feedback again. After a crash or
`kill -9` a Chromebook-style pad stays without feedback, because the kernel
does not restore it; starting the service again and stopping it does.

**Other pads that buzz by themselves**, as in many recent laptops, work like any
pad you press down. The pad decides when it clicks and how that feels, so leave
`press_pressure = 0`, or the click and the buzz come at different pressures.

**MacBook trackpads** work like any other built-in touchpad: Intel models (USB
and SPI) and Apple silicon with the Asahi kernel. None has been tested on real
hardware yet. Apple silicon models are L2s. Intel models are L0, as they report
no pressure per finger. The driver does not play the click on Intel models with
a haptic engine. Some click by themselves, but the 12-inch MacBook from 2015
[gives no click you can feel](https://github.com/ukbodypilot/applespi-haptic)
with the standard kernel.

**Pressure clicks.** Pressure has no common unit: one pad reports 0 to 255,
another 0 to 1023, and most report how much finger touches the pad, not force.
The driver therefore has no default and does not reuse Apple's numbers. Stop
the service and watch the pressure while you rest and press a finger, for
example with `sudo libinput measure touchpad-pressure` or the
`ABS_MT_PRESSURE` lines of `sudo evtest`. Set `press_pressure` above what a
resting or moving finger reaches and `release_pressure` below that press but
still above a light touch:

```toml
schema_version = 1
[touchpad]
device = "auto"
press_pressure = 90      # example only, measure your own pad
release_pressure = 70
force_pressure = 150
```

With pressure clicks on, a clickpad's own switch no longer clicks, since one
press would click twice; separate buttons still work. Values outside the pad's
range turn pressure clicks off with a warning in the log, and the physical
click works. For a few pads that the kernel does not report as clickpads,
libinput has a quirk that ignores a right button
(`-BTN_RIGHT` or `+INPUT_PROP_BUTTONPAD` in `/usr/share/libinput`). It also
applies to the virtual touchpad, so `right` and `middle` from pressure do
nothing there. Leave `press_pressure = 0` on those.

**Not supported:** external pads that share an event node with keyboard keys,
and pads that do not track each finger
(semi-mt, single-touch, or fewer slots than the fingers they count).
Touchscreens, tablets and uinput mirrors are excluded.

**If something goes wrong** the native touchpad comes back: when the service
stops, crashes or is killed, on any read or output error, and within about
three seconds if its input thread hangs. The driver takes the pad over only
while nothing touches it. After a crash or a hang systemd starts the service
again two seconds later and it takes the pad over again, so if the fault
repeats, stop it. Without a working pointer, press Ctrl+Alt+F3, log in and run
`sudo systemctl stop linux-trackpad-driver`.

## Evdev override (`LTD_EVDEV_NODE`)

- `LTD_EVDEV_NODE=/dev/input/eventN`: pin the physical evdev node for the
  grab. Unset (normal) → auto-resolve per hidraw node: sysfs parentage walk,
  then the BT single-node trusted fallback (exactly one BT pad + one
  MT-capable event with `004c`/`0265`-class VID:PID proof, grab-worthy),
  then the untrusted name scan (never grabs).
- The override is explicit-operator trust: it backs a grab like the sysfs
  walk. Empty is ignored (falls through to auto-resolve). Use it when the
  BT fallback logs a DOUBLE-INPUT warning on a multi-device rig, or to pin
  a stable node across renumbering. It fits one trackpad, so while it is set
  the driver serves only one Apple trackpad and any other stays native.

## Action values (`click_*`, `force_*`, `slide_*`, `[gesture]`)

- `none`: no action, no haptic. `empty`: no keys, but haptic still fires on the button levels (`click_*`, `force_*`); `slide_* = empty` stays silent (prefer `none`). A gesture set to `empty` is recognized and does nothing.
- `left | right | middle | back | forward`: mouse buttons.
- Anything else: `+`-joined key combo (e.g. `ctrl+c`). Case-insensitive;
  every segment must be a known key.
- Full name table (138 names, key codes, deliberately-excluded tokens):
  **`docs/KEYS.md`** (generated from `src/proxy.rs` + `src/config.rs` +
  kernel headers — read it, not duplicated here).

**Click areas and dragging.** When you click with one finger and that action
is `"left"`, the desktop handles it as a press of the trackpad.
If its touchpad settings offer click areas, pressing the bottom right or bottom
middle gives a right or middle click. While you hold that click, a second
finger can continue the drag. Other clicks always do what is set here.

A click with several fingers that presses a mouse button drags too: hold it and
move the fingers. The pointer rests for the first 1.5 mm, so a normal right
click does not slip onto an entry of the menu. To scroll while holding the
button instead, set the real count in `[spoof.click]`, for example `2 = 2`.

## Per-binding timing

All fifteen `click_N`, `force_N`, and `slide_N` settings and the three
`[gesture]` actions accept the existing string or an inline action object under their owning table. The object requires
`action` and optionally accepts `stagger_ms`, an integer in **0..=500
milliseconds**; unknown fields, wrong types, missing actions and invalid ranges
fail with the binding named.

```toml
schema_version = 1
enhanced_clicks = true
[click]
click_4 = { action = "super+right", stagger_ms = 0 }
[force]
force_1 = { action = "super+left", stagger_ms = 50 }
[slide]
slide_5 = { action = "super+left", stagger_ms = 50 }
```

- **Positive override:** a fresh mixed action reports its extras group first,
  then holds its pointer buttons down after at least the requested gap.
- **Explicit `0`:** no timed wait. Extras are emitted before pointer buttons in
  the same poll. Slides and cut fresh presses retain the SYN between the groups.
- **Omitted timing:** a string and `{ action = "..." }` are equivalent. Fresh
  mixed slides, gestures and cut-force fresh presses use `combo_stagger_ms` (default 50).
- **Cut floor:** when cut releases a first-level hold to restart force, its
  independent **5 ms release/repress floor** applies before the extras group.
- **Single-group actions:** keyboard-only `alt+f4` and pointer-only `left` have
  no division to delay.

## Examples

Defaults (mirrors `config/default.toml`):

```toml
schema_version = 1
log_level = "info"
enhanced_clicks = true
[device]
polling_rate = 110
[pointer]
speed = 100
output_rate_hz = "auto"
[click]
sensitivity = 30
margin = 5
click_1 = "left"
click_2 = "right"
click_3 = "middle"
click_4 = "none"
click_5 = "none"
[haptics]
haptic = 2
quiet_click = true
force_quiet_click = false
single_release_haptic = true
single_release_ms = 150
[force]
force_offset = 0
force_1 = "none"
force_2 = "none"
force_3 = "none"
force_4 = "none"
force_5 = "none"
transition_mode = "cut"
release_mode = "step"
combo_stagger_ms = 50
[slide]
slide_1 = "none"
slide_2 = "none"
slide_3 = "none"
slide_4 = "none"
slide_5 = "none"
[gesture]
tap_5 = "none"
pinch_in_5 = "none"
pinch_out_5 = "none"
tap_time_ms = 300
pinch_distance_mm = 4
[spoof]
actions_follow_spoof = false
```

Light tune (lighter press, softer click — starting point, verify on hardware):

```toml
schema_version = 1
enhanced_clicks = true
[click]
sensitivity = 30
margin = 5
click_1 = "left"
click_2 = "right"
click_3 = "middle"
[haptics]
haptic = 2
quiet_click = true
[pointer]
speed = 100
```

Force-heavy setup (firm second level for extra actions):

```toml
schema_version = 1
enhanced_clicks = true
[click]
sensitivity = 30
margin = 6
click_1 = "left"
click_2 = "right"
click_3 = "middle"
[haptics]
haptic = 2
force_haptic = 7
[force]
force_offset = 130
force_1 = "ctrl+c"
force_2 = "ctrl+v"
force_3 = "middle"
```

Gesture powers (slide + spoof + cut — verify on hardware):

```toml
schema_version = 1
enhanced_clicks = true
[click]
sensitivity = 30
margin = 5
click_1 = "left"
[haptics]
haptic = 2
[force]
force_offset = 20
force_1 = "left+super"
transition_mode = "cut"
combo_stagger_ms = 50
[slide]
slide_1 = "left"
slide_2 = "middle"
[spoof.click]
2 = 3
```

Opt-in Back/Forward on a firmer press (sensitivity `30`, force at `160`):

```toml
schema_version = 1
enhanced_clicks = true
[click]
sensitivity = 30
click_1 = "left"
click_2 = "right"
click_3 = "middle"
[force]
force_offset = 130
force_2 = "back"
force_3 = "forward"
force_4 = "alt+f4"
```

Window menu under GNOME (one-finger force, cut ends the ordinary click first):

```toml
schema_version = 1
enhanced_clicks = true
[click]
sensitivity = 30
[force]
force_offset = 130
transition_mode = "cut"
force_1 = { action = "super+right", stagger_ms = 50 }
```

Owner force-drag + silent five-finger slide-drag at 50 ms, menu immediate:

```toml
schema_version = 1
enhanced_clicks = true
[device]
polling_rate = 110
[pointer]
speed = 100
[click]
sensitivity = 30
margin = 5
click_1 = "left"
click_2 = "right"
click_3 = "middle"
click_4 = { action = "super+right", stagger_ms = 0 }
click_5 = "none"
[haptics]
haptic = 2
quiet_click = true
force_haptic = 1
force_quiet_click = false
[force]
force_offset = 130
transition_mode = "cut"
combo_stagger_ms = 50
force_1 = { action = "super+left", stagger_ms = 50 }
force_2 = "back"
force_3 = "forward"
force_4 = "alt+f4"
force_5 = "none"
[slide]
slide_5 = { action = "super+left", stagger_ms = 50 }
[spoof.slide]
5 = 1
[spoof]
actions_follow_spoof = false
```

## Troubleshooting

- **Custom clicks do nothing, pointer fine** → gate off. Set
  `enhanced_clicks = true`.
- **Clicks don't fire under firm press** → threshold too high: **lower
  `[click]` `sensitivity`** (e.g. 64 → 30).
- **Clicks flap / double-fire / release too early** → **raise `[click]` `margin`**
  (e.g. 5 → 8).
- **Clicks fire too easily** → raise `[click]` `sensitivity`.
- **Force level never fires** → `[force]` `force_offset = 0` disables it (set > 0),
  or `sensitivity + force_offset > 253` can never fire.
- **No haptic but buttons work** → `[haptics]` `haptic = 0` = silent (same for
  `force_haptic = Some(0)`), or the action is `none` (use `empty` for
  haptic-without-keys).
- **Five-finger gesture never fires** → land all fingers together. Tap: lift
  sooner or raise `[gesture]` `tap_time_ms`. Pinch: lower `pinch_distance_mm`.
  Both: touch more lightly, since a mapped press wins, also one made while
  landing. `log_level = "debug"` logs every recognized gesture.
- **`invalid [device] polling_rate` / init floor error** → config accepts
  `16..=110` at init, `1..=110` at parse with `> 110` rejected; stay in `16..=110`.
- **`unknown field` on load** → typo (`deny_unknown_fields` at every level);
  compare spelling against the table above.
- **Edited config, nothing changed** → lift all fingers, then look for a
  `config:` line in `journalctl -u linux-trackpad-driver`: `applied` names the
  files in use, `not applied` says why a file was rejected. Check precedence:
  `-c` beats `$LTD_CONFIG` beats your file beats the installed file beats
  defaults. If the log says user files are not used, the service sets
  `LTD_CONFIG` (`systemctl show -p Environment linux-trackpad-driver`).
- **`unsupported schema_version`** → file is pre-v1 or future; set
  `schema_version = 1`.

## Migrating from `magic-trackpad.conf`

The old driver read `~/.config/magic-trackpad/magic-trackpad.conf`. Its key
names and values carry over, but not its flat layout: every key now belongs to a
section, and `schema_version = 1` is required. The old file is never read; write
the keys you want to keep to `~/.config/linux-trackpad-driver/config.toml`:

| old key | new place |
| --- | --- |
| `log_level` | top level |
| `polling_rate` | `[device]`, system file only. Values above 110 are rejected: 110 is what the hardware reaches, so old `500` becomes `110` (the default) |
| `speed` | `[pointer]` |
| `sensitivity`, `margin`, `click_1` … `click_5` | `[click]` |
| `haptic`, `quiet_click`, `force_haptic`, `force_quiet_click` | `[haptics]` |
| `force_offset`, `force_1` … `force_5` | `[force]` |

Leave out keys that equal the defaults above. `ltd doctor` names any key that is misplaced or out of range.
