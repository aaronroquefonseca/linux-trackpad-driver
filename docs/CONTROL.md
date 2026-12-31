# Control socket

`/run/linux-trackpad-driver/control.sock` lets a settings app see the connected
trackpads and their touches, the settings that apply to each, and every
setting's limits, and try settings for up to a minute. To change settings for
good, an app writes the [user file](CONFIG.md#user-file), which the driver
applies at once. The driver never writes a file or presses a key for an app.

## Rules

- A Unix stream socket. Each message is one JSON object on one line, UTF-8.
- Only the user who is active on `seat0` gets answers, also with `-c` or
  `$LTD_CONFIG`. Others get the error `refused` and are disconnected. A switch
  to another user disconnects the previous one's apps.
- At most 4 connections, and 256 KiB for a request. A client that sends more, or
  takes none of its answers for 5 seconds, is disconnected.
- Ignore fields you do not know. New fields, methods and values may appear
  without a new `protocol` number; it rises only when something existing changes
  its meaning.
- The socket is gone while the service is stopped, and new after a restart. A
  daemon started with `$LTD_SOCKET` uses that path plus `.control` instead.

A request has a `method`, an `id` of your choice that comes back in the answer,
and `params` if the method takes any:

```json
{"id": 1, "method": "check", "params": {"text": "schema_version = 1\n"}}
{"id": 1, "result": {"problems": []}}
{"id": 2, "error": {"code": "unknown_method", "message": "no such method"}}
```

Events have an `event` instead of an `id` and can come before an answer.

Error codes: `bad_request`, `unknown_method`, `refused`. When the request could
not be read, `id` is `null`. `message` is for developers.

## `hello`

`{"protocol": 1, "driver": "0.1.5"}`

## `schema`

`settings`: every setting except `schema_version`, each with

| field | meaning |
| --- | --- |
| `key` | Dotted key, for example `click.sensitivity`. Inside a `[[trackpad]]` section it is the same key. |
| `type` | `switch` (true or false), `number`, `choice`, `text` or `action`. |
| `min`, `max` | `number`: limits of the whole number. |
| `also` | `number`: values allowed besides that range, such as `"auto"` or `0`. |
| `choices` | `choice`: the allowed words. |
| `default` | Value when no file sets it. |
| `unit` | `Hz`, `%`, `ms`, `mm` or `null`. |
| `scope` | `trackpad`: also in a `[[trackpad]]` section. `driver`: only for all trackpads. `system`: only in the system file; ignored in a user file, which `check` does not call a problem. |

An `action` is a string of key names joined by `+`, `none`, `empty`, or an object
`{"action": "...", "stagger_ms": 0..500}`; see
[Action values](CONFIG.md#action-values-click_-force_-slide_-gesture).

`keys`: the key names, each with `name`, `group` (`mouse`, `modifier`,
`navigation`, `media`, `browser`, `system`, `letter`, `digit`, `function`) and
`same_as`, the preferred name for the same key.

## `check`

`params.text` is the whole text of a user file. `problems` lists what is wrong
with it on top of the current system file; when it is empty, the driver would
apply the file. Nothing is saved.

| field | meaning |
| --- | --- |
| `key` | The setting, or `null` for a problem of the whole file. |
| `trackpad` | Number of the `[[trackpad]]` section, from 1, or `null`. |
| `line` | Line of a syntax error, from 1, or `null`. |
| `message` | What is wrong, in English. |

A syntax error hides the others. Values that depend on each other, ids, and
types of whole tables are checked once the single values are right.

## `subscribe`

After the empty result, the driver sends the whole state, and again after every
change, at most four times a second:

```json
{"event": "state", "data": {"files": {}, "trackpads": [], "trying": false}}
```

`trying` is `true` while settings from [`try`](#try) are used in place of the user
file's.

`files.system` and `files.user` tell what became of a save. `user` is `null` when
user files are not used (`-c` or `$LTD_CONFIG`).

| field | meaning |
| --- | --- |
| `path` | The file, for display. |
| `status` | `applied`, `absent`, `loading`, or `rejected`: the last good version stays in use. `user` stays `loading` until the system file has been valid once. |
| `hash` | 64-bit FNV-1a of the bytes last read, as 16 hex digits, or `null`. |
| `problems` | As in `check`. |

A save has arrived when `hash` is that of the text you wrote. It is in use on a
trackpad when `status` is `applied` and that trackpad's `waiting` is `false`.

`trackpads` lists the connected ones, Apple trackpads first:

| field | meaning |
| --- | --- |
| `node` | Kernel node. Unique now, but another trackpad can get it later. |
| `name` | Device name. |
| `ids` | What `id` in a `[[trackpad]]` section can be, best first. |
| `connection` | `usb`, `bluetooth` or `built_in`: the bus, so a built-in touchpad on USB is `usb`, except in a MacBook. |
| `model` | `magic_trackpad_usb_c`, `magic_trackpad_lightning`, `macbook` or `other`. |
| `color` | The number an Apple trackpad has for its color, or `null` when it is not known. `34` is black; no other number has been confirmed. |
| `native` | `null` when this driver serves it. Otherwise why the desktop uses it directly, as `reason` and perhaps `detail`: `off` (`enhanced_clicks`), `starting` (not taken over yet; `detail` says what is in the way, if known), `not_selected` (`[touchpad] device`) or `unsupported`. |
| `waiting` | The saved settings are not in use yet, because it is being touched. |
| `size_mm` | Width and height, or `null` for a touchpad that is not served. |
| `max_fingers` | How many fingers it can count, up to 5. |
| `pressure` | `null` without pressure. `min` and `max` in the pad's own units, `units_per_gram` if they mean something outside it, `default_press` and `default_release` when `[touchpad] press_pressure = 0` still clicks by pressure. Each is `null` when unknown. |
| `haptics` | Whether the driver plays the click feedback. |
| `report_hz` | Measured rate of its reports, or `null` until it was moved. |
| `output_hz` | Rate of smoothed positions, `0` = as reported, `null` until known. |
| `settings` | For every key: `value`, `from` (`default`, `system` or `user`, or for a `[[trackpad]]` section `system_trackpad` or `user_trackpad`), and `used`, whether the key can do anything on this trackpad. |

Values are written as in the file. The same Magic Trackpad on USB and on
Bluetooth is two entries with different ids.

## `try`

Uses `params.text`, the whole text of a user file, in place of the user file for
`params.seconds`, 1 to 60. The answer has `problems` as in `check`; if there are
any, nothing changes. In `subscribe`, these settings have the `from` of the user
file's, and `waiting` counts for them too.

It ends when the time is up, with `"text": null`, when the connection that
started it closes, and when the user changes; like those of the user file, the
settings stay until the next user's file is read, at most 0.25 s. The driver keeps the time, so it
ends even if the app hangs or no click works any more. The last `try` wins: the
end of an older one's time or connection does not end it, but `"text": null` ends
it from any connection. New settings apply at most five times a second, the last
ones always. With `-c` or `$LTD_CONFIG`, which turn user files off, it is
`refused`.

- To keep the settings, write them to the user file, wait until it is `applied`
  with your `hash`, and then end the trial. Nothing changes in between.
- To test actions without sending them, set every action that is not `none` to
  `empty`, also in the user's `[[trackpad]]` sections. The click can still be
  felt, and `watch` tells which setting it was. Clicking is not possible
  meanwhile.
- To see the pressure of a built-in touchpad this driver does not serve yet, try
  `[touchpad] device = "auto"`.

## `watch`

Sends touches until `params.on` is `false`, for example:

```json
{"event": "live", "data": {"hidraw4": {
  "touches": [{"id": 1, "pressure": 57}],
  "pressed": "click",
  "fired": [{"key": "click.click_1", "action": "left"}]
}}}
```

`data` has every trackpad with news, by `node`. Only served ones report.

| field | meaning |
| --- | --- |
| `touches` | All fingers on it. `pressure` in the same units as in `subscribe`, or `null`. `id` stays the same until the finger lifts. There are no positions: they would tell any app what is tapped on an on-screen keyboard. |
| `pressed` | `click`, `force` or `slide` while that level is held, or `null`. A built-in touchpad's own button counts as `click`, even if the desktop handles it and nothing is `fired`. |
| `fired` | Actions that started since the last message: the setting and its value. |

At most 60 messages a second. An app that reads slowly gets fewer touches, but
every action, unless more than 256 wait for it on one trackpad or the driver
itself falls seconds behind. The last message of a touch has no `touches` and no
`pressed`, also when the trackpad is unplugged. What happens while the screen is
locked, as far as logind knows, is not sent, from at most two seconds after
locking. An app that reads slowly can still get the last message from before.

With `"reports": true` in `params`, each trackpad also has `reports`, for what
needs more than 60 values a second: everything it reported since the last
message, in order, also when nothing changed. Then there are at most 125 messages
a second.

| field | meaning |
| --- | --- |
| `at` | When the driver handled it, in microseconds of `CLOCK_MONOTONIC`. |
| `touches`, `pressed` | As above, at that moment. On a Magic Trackpad, each touch also has `spot`, the shape of its contact in the pad's own units: size, longer side, shorter side, and which way it points (-4 to 3). Not where it is. |
| `fired` | Actions that started with it. |

The message has `"lost": true` when some before it are missing, because the app or
the driver was too slow. Asking for `watch` again without `reports` ends them.

## `buzz`

Plays the feedback `params.kind`, `click`, `force` or `release`, on the trackpad
`params.node`, as the newest settings have it, tried ones and those still
`waiting` included. A built-in touchpad plays the strength it has in use. At most
one in 0.1 s, others are `refused`. Without an effect on a trackpad that has a
click or force press held, is not served or has no `haptics`.

## Example

```sh
printf '{"id":1,"method":"hello"}\n' |
  socat -t1 - UNIX-CONNECT:/run/linux-trackpad-driver/control.sock
```
