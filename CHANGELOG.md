## [0.1.14] - 2027-01-02

### Highlights

- You can try force clicks without the normal click before them in Trackpad Studio. It is in the Force click panel under **Experimental**, off by default and only for Magic Trackpads ([#198](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/198)).
- Switches in Trackpad Studio no longer get stuck halfway and lose your click ([#198](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/198)).
- The tests in Trackpad Studio now start a round only once the driver uses its settings. In 0.1.13, a round could run with the settings of the one before if a finger stayed on the trackpad ([#193](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/193)).
- You can choose an external USB or Bluetooth touchpad by its name. This is experimental and was not tried on a real one yet ([#192](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/192)).
- Trackpad Studio has an **About and Feedback** window with the versions of the app and the driver, and links to the website, GitHub, the changes, the discussions and the issues. The tests moved there from the main menu ([#195](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/195), [#197](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/197), [#199](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/199)).

### Details

#### Features

- Show the driver's version, and move the tests to the feedback ([#199](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/199)) (app) ([feb548f](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/feb548f6313e7b04ab875f9e78674d4ef5163e15))
- Add the experimental direct force click to the settings ([#198](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/198)) (app) ([25c89a6](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/25c89a6f0abbec10f3b760325c394cd12277c9a6))
- End the page with the project's links on GitHub ([#194](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/194)) (site) ([c8d2e20](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/c8d2e20bbf91b6148043fd0b6caf57f32beb54a3))
- Link to what is new in the about window ([#197](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/197)) (app) ([cca4255](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/cca42550a6ddb430395381d060c2229fe1eb2b7f))
- Add an about window with links to the project ([#195](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/195)) (app) ([0a47a4b](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/0a47a4b574c7c65d59c3462c74bde670e6fa7481))
- Demonstrate force clicks and pointer smoothing ([#191](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/191)) (site) ([e1e7a91](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/e1e7a9197ddff125115a44c70e1b2d8b3fd85a84))
- Support external USB and Bluetooth touchpads by name ([#192](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/192)) (touchpad) ([efc0165](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/efc0165fd19d989ad45ea9b560266f6359a961e7))

#### Bug Fixes

- Start a test only once the driver uses its settings ([#193](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/193)) (app) ([bfefad5](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/bfefad5e7a9ea39a886bb2d1585267a304c35257))

#### Miscellaneous

- Say what the driver does now in the descriptions ([#196](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/196)) (packaging) ([212210b](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/212210bfa56cf9478d5fda8aa927b9e2c7999088))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.13...v0.1.14

## [0.1.13] - 2026-12-31

### Highlights

- A force click with two or three fingers no longer repeats when pressure moves from one finger to another. 0.1.12 fixed this only for normal clicks ([#183](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/183)).
- A force click that replaces the click no longer clicks a second time when you ease off. That second click could count as a double click, or close the menu that a right click had just opened ([#189](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/189)).
- With swapped mouse buttons (left-handed mode), a two-finger click is a right click again ([#179](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/179)).
- The pressure picture in Trackpad Studio follows your finger much more closely. It now shows every report of the trackpad, about 90 to 110 a second, without steps in the line ([#184](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/184), [#186](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/186)).
- Trackpad Studio has two tests that record how you press, under **Tests…** in the main menu. They help to make the driver better for more people than its developer. Nothing is sent: you get a file, see exactly what is in it, and decide whether to share it ([#181](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/181), [#187](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/187)).
- Experimental: a force click can skip the normal click before it. It is off by default, only for Magic Trackpads, and may still change or go away. To try it, set `direct_rise = 15` under `[force]` in the config file ([#185](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/185), [#188](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/188)). Thanks to Stropitor for the idea ([#155](https://github.com/aaronroquefonseca/linux-trackpad-driver/issues/155)).

### Details

#### Features

- Add a press test for tuning the direct force click ([#187](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/187)) (app) ([d441359](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/d44135950fd4d68b62dfefddc91e4ef39e6eafbf))
- Click sooner when a press is no direct force click ([#188](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/188)) (clicks) ([4b0d913](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/4b0d9137d71f5115653720a4ad34640241ceaa4f))
- Add an experimental way straight to a force click ([#185](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/185)) (clicks) ([4c96981](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/4c96981d706a052849a5c521fc1a03149158022f))
- Draw slow presses without steps ([#186](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/186)) (app) ([d9a50bf](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/d9a50bff61b7953288f9f621fb99cc489bebe2a2))
- Draw every report of the trackpad in the pressure preview ([#184](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/184)) (app) ([1ed3215](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/1ed3215f8d6697be7d18fe55826433428e8cd456))
- Add an interaction test that records finger pressure ([#181](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/181)) (app) ([0b5c5c7](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/0b5c5c790c2b883f6d2ab42bde7d33e3b35a6f7d))
- Send every report to an app that asks for them ([#180](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/180)) (control) ([2996f41](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/2996f418096f4b4f8d7974c1a07e46618f6ebd35))

#### Bug Fixes

- Do not click again after a force click that replaced the click ([#189](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/189)) (proxy) ([6056370](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/605637054f5afe227044f776ded0508c99365add))
- Do not force click twice when pressure moves between fingers ([#183](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/183)) (clicks) ([4d76553](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/4d7655345f27d21dab37e6a9d6b16a40b32bac78))
- Keep the right click with swapped mouse buttons ([#179](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/179)) (udev) ([bf17178](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/bf171781c19b4d37cafd920455d048d067445b41))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.12...v0.1.13

## [0.1.12] - 2026-12-31

### Highlights

- Clicks with two or more fingers feel much more consistent. The driver now looks at all the fingers in a click together, so pressure moving from one finger to another no longer ends the click or causes an accidental double click ([#177](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/177)).
- You can hold a click and move the pointer with another finger, for example to drag something across a large screen. Before, this scrolled ([#168](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/168)). Thanks to Stropitor for the idea ([#164](https://github.com/aaronroquefonseca/linux-trackpad-driver/issues/164)).
- You can also drag with a two-finger right click or a three-finger middle click. The pointer follows one finger at full speed, and you can continue with another one ([#169](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/169), [#173](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/173)).
- The click areas in your desktop's touchpad settings work now: bottom right for a right click, bottom middle for a middle click ([#168](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/168)). Thanks to Stropitor for reporting it ([#165](https://github.com/aaronroquefonseca/linux-trackpad-driver/issues/165)).
- A Magic Trackpad clicks normally again after the driver stops. Before, you had to turn it off and on ([#170](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/170)). If the driver crashes, that still doesn't work until it starts again.
- With `enhanced_clicks = false`, the trackpad now clicks by itself. Before, it could stop clicking completely ([#172](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/172), [#174](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/174)).
- The service no longer starts a second driver while another one is still running ([#171](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/171)).
- Right and middle clicks now follow your desktop's mouse settings, such as left-handed mode ([#168](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/168)).

### Details

#### Features

- Drag with a right or middle click ([#169](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/169)) (proxy) ([192aa65](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/192aa65010e21c35609e9cd5487c80718bca8043))

#### Bug Fixes

- Do not click twice when pressure moves between fingers ([#177](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/177)) (clicks) ([810b11d](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/810b11db1acb4bebd5bfc14b991e20f83f084a64))
- Keep full pointer speed when dragging with several fingers ([#173](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/173)) (proxy) ([9989ea0](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/9989ea0be2cfab187f5307671ed34358de1126d9))
- Correct the click mode in both directions over USB ([#174](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/174)) (init) ([7ba557d](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/7ba557d48bb9feb8bb80cd2b15564e0a7a6572b7))
- Give the buttons their own pressed look ([#176](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/176)) (site) ([d7edc70](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/d7edc7070f0cf981edb4eaab918bcee9531903c9))
- Stop the trackpad picture turning blue on touch ([#175](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/175)) (site) ([1d0d3c1](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/1d0d3c123ca6f6750754268b601362caad568980))
- Let the trackpad click by itself with the click engine off ([#172](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/172)) (init) ([31d476e](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/31d476e5d6c9f10fdc1a4b2e93bef5e2f913eb07))
- Keep the lock directory when the service stops ([#171](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/171)) (systemd) ([68fb254](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/68fb2545e60b2b4210a91391e40880dc17ec33db))
- Give the click back when the driver stops ([#170](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/170)) (init) ([08f3422](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/08f34222532d176ffbf40db4bd7788794db77af6))
- Make the virtual Magic Trackpad a clickpad ([#168](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/168)) (proxy) ([cbadbbf](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/cbadbbff853a2dc26f057acd0db607f91b04cd22))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.11...v0.1.12

## [0.1.11] - 2026-12-29

### Highlights

- Trackpad Studio now saves only what you keep. You can try changes right away, and they are saved when you press Looks Good ([#160](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/160)).
- If you close Trackpad Studio with unsaved changes, it asks whether to keep them. If it crashes or your computer turns off, the driver goes back to your saved settings ([#160](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/160)).
- The Chinese versions now say more clearly that unsaved changes are only being tried. Thanks to velade for the wording, and for the idea behind the new way of saving ([#162](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/162)).
- The Arch Linux packages now depend on `libgcc` instead of `gcc-libs`, which is no longer part of Arch's base system ([#166](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/166)).
- You can install the driver and Trackpad Studio on NixOS. This was tested in a virtual machine, not on a real computer yet ([#163](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/163)).
- Trackpad Studio has an AUR package that follows the newest code, `linux-trackpad-driver-app-git` ([#159](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/159)).
- The project has a [website](https://aaronroquefonseca.github.io/linux-trackpad-driver/) and a shorter README ([#161](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/161)).
- The driver itself works the same as in 0.1.10.

### Details

#### Features

- Package the driver and Trackpad Studio for NixOS ([#163](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/163)) (nix) ([5919ee5](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/5919ee5fec1f8c6020594f20fa95443a4dbc67be))
- Add an AUR git package for Trackpad Studio ([#159](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/159)) (packaging) ([45db64a](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/45db64a66cbc3b604e24c181cdf6a7d5c29b3032))

#### Bug Fixes

- Depend on libgcc instead of gcc-libs ([#166](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/166)) (packaging) ([b12a4ed](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/b12a4ed54171f462671213f1e4e25fce3ffb089d))
- Say in Chinese that unsaved changes are only being tried ([#162](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/162)) (app) ([f9a4c33](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/f9a4c33576162ebb71fd12bd6b9b112c7e4b457e))
- Save changes only when the user keeps them ([#160](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/160)) (app) ([1263610](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/12636109dce363168688eab7860b8768dd75bc51))

#### Documentation

- Add a website and rewrite the README ([#161](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/161)) (site) ([607f42b](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/607f42b0dd894f5c62f5441792f7a0b3923fbf5a))
- Update the policy and report through GitHub's private form ([#158](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/158)) (security) ([10e1d09](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/10e1d096e7e524974880f27c6a3f36ef44154afa))
- Explain how to contribute ([#157](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/157)) (contributing) ([6cbed5a](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/6cbed5a50ab5c4df230705f215966ba6d2dd315e))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.10...v0.1.11

## [0.1.10] - 2026-12-28

### Highlights

- In Trackpad Studio, open a finger count’s Force click action to choose Replace the click or Add to the click for that action.
- Use default follows the shared setting under For every action. Existing configurations keep their behavior.
- If you set an action to follow the finger count Linux sees, its transition follows the same count.
- In TOML, set an override under `[force.transitions]`, for example `1 = "continuous"` to add a one-finger force click to the held click.
- Update both Trackpad Studio and the driver to use the new control. If you downgrade the driver to 0.1.9 or earlier, remove any `[force.transitions]` entries first.

### Details

#### Features

- Configure transitions per finger count ([#153](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/153)) (force) ([b25fdd9](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/b25fdd96fe5d7b25a2c8c4ed1cf6294c85f161a5))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.9...v0.1.10

## [0.1.9] - 2026-12-27

### Highlights

- Use Trackpad Studio in Spanish, Brazilian Portuguese, Simplified Chinese or Traditional Chinese. It follows the language of your system, and you can pick another one in the menu at the top right ([#149](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/149)).
- The app menu entry is translated too, so you can find Trackpad Studio by searching in your language ([#149](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/149)).
- The Actions page stays in place when you change the number of fingers. Shortcuts are now below the name of their action, so that long names fit ([#150](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/150)).
- Picking a trackpad color no longer overwrites a damaged `app.toml`. The app tells you what is wrong with the file instead ([#149](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/149)).
- The driver itself is the same as in 0.1.8, and its own messages stay in English.

### Details

#### Features

- Add Spanish, Portuguese and Chinese ([#149](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/149)) (app) ([adb9340](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/adb934016c8f7dee2f26b3581de586af4f5b1070))

#### Bug Fixes

- Keep the actions page steady when the finger count changes ([#150](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/150)) (app) ([1e1038c](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/1e1038c2fc23f38651a13a5f8cc8b03b65086634))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.8...v0.1.9

## [0.1.8] - 2026-12-26

### Highlights

- Let a force click end everything at once: with `release_mode = "all"` in `[force]`, easing off releases the click too and plays a single pulse. In Trackpad Studio it is "Always once" under "Buzz after a force click" ([#146](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/146)).
- Set how quickly you have to lift for a force click to end with one pulse, with `single_release_ms` in `[haptics]` or "Time to lift" in the app. The default stays at 150 ms ([#146](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/146)).
- Point out old copies of the service files in `/etc/systemd/system` and of the udev rules in `/etc/udev/rules.d`. They came from the old manual install steps and hide the packaged files, which can keep Trackpad Studio from working. The packages warn about them, and `ltd doctor` and the app show how to remove them ([#147](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/147)).
- Install Trackpad Studio on Arch Linux without compiling it: `yay -S linux-trackpad-driver-app-bin` ([#145](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/145)).
- Going back to 0.1.7 or older: remove `release_mode` and `single_release_ms` from your settings first, because older drivers reject files with settings they do not know.

### Details

#### Features

- Choose how a force click lets go ([#146](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/146)) (haptics) ([3fa1fdb](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/3fa1fdb4a1697d6f6acad8eb4971fcf0b6e729da))
- Add a prebuilt AUR package for Trackpad Studio ([#145](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/145)) (packaging) ([3fcdda6](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/3fcdda6da536c111cb7fc63f878cd0d09507679a))

#### Bug Fixes

- Point out old service files that hide the packaged ones ([#147](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/147)) (systemd) ([1e95584](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/1e95584ac18f2d8272f4c238a848fe2b5aad68b3))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.7...v0.1.8

## [0.1.7] - 2026-12-25

### Highlights

- Add Trackpad Studio, an optional desktop app for the settings. It is a package of its own, `linux-trackpad-driver-app`, and the driver works the same without it ([#127](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/127), [#141](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/141), [#142](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/142)).
- Smooth pointer, scroll and gesture motion on every display, not only when the monitor is faster than the trackpad. Where smoothing was off before, it adds about one report of delay; `output_rate_hz = 0` in `[pointer]` turns it off ([#135](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/135)).
- Follow Apple trackpads sooner and more evenly while smoothing. On recorded motion, the delay went from 13.8 to 12.6 ms over Bluetooth and from 10.1 to 9.6 ms over USB ([#139](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/139)).
- Run a Magic Trackpad at its full 110 reports per second over USB, instead of 109. Bluetooth does not change ([#137](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/137)).
- Play the release pulse of a force click when its action ends, not when the finger lifts later ([#134](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/134)).
- Tell settings apps the color of a Magic Trackpad through the control socket ([#136](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/136)).

### Details

#### Features

- Build a .deb and .rpm of Trackpad Studio ([#142](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/142)) (packaging) ([b6cb93d](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/b6cb93db2467da62d46354b12a26d7a600405a5c))
- Add an AUR package for Trackpad Studio ([#141](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/141)) (packaging) ([f55c734](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/f55c734f25225d0dfdad5911cba810c994affbaa))
- Add Trackpad Studio, a settings app ([#127](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/127)) (app) ([04835bf](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/04835bfb7a1905eb35c1893a4a0cc770dbda8aa3))
- Tell settings apps the color of a Magic Trackpad ([#136](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/136)) (control) ([eff1471](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/eff1471cba70eabc11a6c53aa34c434da0d1810d))

#### Bug Fixes

- Ask USB trackpads for the exact report interval ([#137](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/137)) (init) ([decf590](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/decf5908cbb4ac198a61dfdd2d6ccfd8ea2e9a06))
- Smooth motion on every display with automatic output rate ([#135](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/135)) (pointer) ([01659e3](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/01659e30a6f345b38cd4d3731bb2763c275fe0db))
- Play the force release pulse when the force action ends ([#134](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/134)) (haptics) ([090a8dd](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/090a8dd1f6fb26d084e608f74b9e2ef9cf4a8ff2))

#### Tests

- Do not look at the real trackpad ([#140](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/140)) (daemon) ([8d7d2c9](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/8d7d2c919a951b70a3061f8e5794b56009171153))
- Measure delay and evenness on recorded motion ([#138](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/138)) (proxy) ([ce65ff6](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/ce65ff6aa663b9860b0d0c29a3f4e1fb9d6644b6))

#### Performance

- Follow Apple trackpads sooner and more evenly ([#139](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/139)) (proxy) ([cbcd3ba](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/cbcd3ba45e59c568fc3330913a0a9a1fa1f340b0))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.6...v0.1.7

## [0.1.6] - 2026-12-24

### Highlights

- Smooth pointer, scroll and gesture motion when a monitor refreshes faster than the trackpad reports. On by default; `output_rate_hz = 0` in `[pointer]` turns it off ([#115](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/115)).
- Use several Apple trackpads at the same time, instead of only the first one. Not yet tested with two real trackpads ([#121](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/121)).
- Apply saved settings at once, without a restart, and let each user override single settings in `~/.config/linux-trackpad-driver/config.toml` ([#125](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/125)).
- Give each trackpad its own settings with `[[trackpad]]` sections ([#126](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/126)).
- Bind five-finger tap, pinch in and pinch out to keys or mouse buttons. Off by default ([#116](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/116)).
- Use a laptop's own touchpad through `[touchpad]`. Off by default and experimental: tested on one Dell laptop, but on no MacBook and on no touchpad whose click feedback the driver plays, as in Chromebooks ([#117](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/117), [#122](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/122), [#123](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/123)).
- Play one release pulse after a force press, on full liftoff, instead of two; an option proposed and written by velade that is now the default. `single_release_haptic = false` in `[haptics]` brings the second one back ([#113](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/113), [#114](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/114)).
- Add a local control socket for settings apps: it shows trackpads and settings, tries settings for up to a minute, plays test feedback, and reports finger count, pressure and actions, never where fingers touch. Any app of the active user can use it; see `SECURITY.md` ([#128](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/128), [#130](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/130)).
- Keep the good half of a damaged double report ([#112](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/112)), and refuse deeply nested config files instead of crashing ([#126](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/126)).
- Migration: if you copied the systemd units to `/etc/systemd/system`, install the new copies, because the old ones turn user settings files off; see `INSTALL.md`.

### Details

#### Features

- Live touches, test feedback and temporary settings ([#130](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/130)) (control) ([c02cf3f](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/c02cf3facd9404fda4e48e43d0caac6c85d508b0))
- Read-only socket for settings apps ([#128](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/128)) (control) ([aa0c3a6](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/aa0c3a61815e6cedd6c7bbca8509de7357212430))
- Optional settings per trackpad ([#126](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/126)) (config) ([738e4b4](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/738e4b4474689440e11ae514994adff113ab2223))
- Per-user settings that apply live ([#125](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/125)) (config) ([95820d5](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/95820d5c3acad7835c82c5f1657229fe1e124bb7))
- Serve several Apple trackpads at the same time ([#121](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/121)) (daemon) ([313f5a5](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/313f5a507bbceb72ca03f5bc7690837fe6203d9c))
- Drive the haptics of L2s touchpads ([#123](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/123)) (touchpad) ([5e5131f](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/5e5131fe642026e88e4f0519b8f48afeff2f95b4))
- Support MacBook trackpads ([#122](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/122)) (touchpad) ([5475f16](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/5475f169db176900eed8693ad86552a63be5ff2a))
- Support built-in non-Apple touchpads ([#117](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/117)) (touchpad) ([973a481](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/973a481cd1983b03223c7cc45c2e546114b37072))
- Add five-finger tap and pinch ([#116](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/116)) (gestures) ([0d6589d](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/0d6589d3ffd0f48590e1dbc35c8ba9b6f97abdec))
- Smooth motion on high-refresh monitors ([#115](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/115)) (pointer) ([a443ed1](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/a443ed1ec6ab97ace007accf3cef49500f95695a))
- Use a single release pulse by default ([#114](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/114)) (haptics) ([55690b2](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/55690b2a382b4e89aed5b69f62c84f0852c1dfa2))
- Add single_release_haptic option for native macOS feel ([#113](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/113)) (haptics) ([bf611db](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/bf611db99755a7db768ec657e7d714bbf241b869))

#### Bug Fixes

- Keep the good half of a malformed 0xf7 double report ([#112](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/112)) (pump) ([9fd31f9](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/9fd31f979ac149b3094aa8932bf14c85e6beeba3))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.5...v0.1.6

## [0.1.5] - 2026-12-09

### Highlights

- Keep finger-count spoofed touches continuous when a spoof starts, ends or changes size, so libinput no longer sees short synthetic touches it could read as a phantom tap; spoofed contacts use ids that never collide with physical fingers ([#104](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/104)).
- Keep the virtual pointer working while a 2-in-1 is folded into tablet mode ([#101](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/101)).
- Exit cleanly when the input pump worker dies, so systemd restarts the service and the trackpad grab is released ([#103](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/103)).
- Retry a haptic endpoint whose open failed instead of staying log-only until the next attach ([#105](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/105)).
- Grab the multitouch input node when a trackpad exposes several, and report a failed resume scan instead of treating it as no device ([#107](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/107), [#106](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/106)).
- Declare Rust 1.88 as the minimum supported version ([#102](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/102)).

### Details

#### Bug Fixes

- Keep spoofed touches continuous across spoof changes ([#104](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/104)) (proxy) ([ffef8a6](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/ffef8a6d283e0bfce8508d56bb1d463154fee7d0))
- Retry a haptic endpoint whose open failed ([#105](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/105)) (daemon) ([e034a89](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/e034a89d7f5f7e5158a0bef316bad7d67d28bd26))
- Prefer the multitouch child when grabbing ([#107](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/107)) (evdev) ([8b0c034](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/8b0c034be2bcfde2385dcc2b9a2d0d68460ceddc))
- Exit when the pump worker dies ([#103](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/103)) (daemon) ([390dbde](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/390dbde975ab5ae63fe6b89f1733debd110ff4b4))
- Report a failed trackpad scan instead of an empty one ([#106](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/106)) (resume) ([216c2dc](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/216c2dc6f635a927186c208030ee8af9d2e608d4))
- Declare Rust 1.88 minimum supported version ([#102](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/102)) (build) ([bf16fc8](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/bf16fc8d1cbf98cb8f1bea056ec2355600282a93))
- Keep the virtual pointer active in tablet mode ([#101](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/101)) (udev) ([50e2cbe](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/50e2cbe316115ab64cf089c5203b4484182ceb37))

#### Documentation

- Match config selection and BT init in the checklist ([#108](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/108)) (testing) ([be59838](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/be598386c5bab1f07bcfd6fa740d8fc05ffee7fe))

#### Refactoring

- Move uinput and haptic backends into submodules ([#110](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/110)) (proxy) ([01e79c7](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/01e79c75807c388565ce88801849f9baeb705e71))
- Keep attach health read-only ([#109](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/109)) (daemon) ([7517674](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/751767450e39773d6f41ee38a3e5c2cf7b8b7d52))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.4...v0.1.5

## [0.1.4] - 2026-11-04

### Highlights

- Stop unexpected left clicks when one finger rests on the pad while two or three additional fingers tap ([#99](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/99)).
- Keep resting contacts continuous while other fingers approach, lift, or change order in device reports, preventing false taps in libinput.
- Give genuine new touches fresh tracking identities, including when the hardware reuses a finger ID.
- Preserve contact lifetimes and cleanup when finger-count spoofing changes the virtual touch stream.
- Protect the fix with six isolated regressions; hardware A/B testing confirmed the original phantom returned with the previous driver and could not be reproduced with the fix.

### Details

#### Bug Fixes

- Prevent phantom taps from contact slot reassignment (proxy) ([619a201](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/619a20163b071c23e1f29b180aa6d73a4905e77a))

#### Miscellaneous

- Add CodeRabbit config for OSS reviews ([#98](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/98)) (ci) ([b0ad8c5](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/b0ad8c561dab1980ed246097128d15a26d14c8de))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.3...v0.1.4

## [0.1.3] - 2026-10-27

### Highlights

- Bluetooth that works: the driver now arms the trackpad on Bluetooth connect, reconnect, resume, and every 30 s verify tick (multitouch + host-click reports), fixing dead multitouch, broken force click, and wrong multi-finger clicks ([#95](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/95), closes [#42](https://github.com/aaronroquefonseca/linux-trackpad-driver/issues/42)).
- One press, one click: a deep press no longer emits a triple burst on the wire — staged force edges join continuously instead of cutting level-1 keys, and single-frame Bluetooth dips ride out the release hold ([#95](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/95)).
- Stuck-click protection over radio links: transient Bluetooth read gaps no longer tear down the session mid-click, so link hiccups cannot synthesize phantom press/release pairs ([#95](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/95)).
- Tolerant Bluetooth parsing: legacy `0x28` reports decode as Bluetooth frames, trailing bytes no longer drop whole frames, and half-good `0xF7` doubles keep their good half ([#95](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/95)).
- No more double input over Bluetooth: single-node Bluetooth resolution is now trusted for the evdev grab, with loud fallback warnings instead of silent native-plus-proxy duplication ([#95](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/95)).
- Hermetic test suite: the resume-tick test no longer scans host hardware, so packaged builds pass `check()` on machines with the trackpad attached ([#96](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/96)).

### Details

#### Bug Fixes

- Hermetic resume tick vanish test, no host scan ([#96](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/96)) (test) ([b23f864](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/b23f864ca7e9b2899f4a641ad83e66cea3c296ba))
- Complete Bluetooth bring-up, parsing, suppression and click staging ([#95](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/95)) (bt) ([d678ee2](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/d678ee200a6fcb1254700feef0545e76850a8d4a))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.2...v0.1.3

## [0.1.2] - 2026-10-19

### Highlights

- Stop stuck fingers: terminate virtual contacts when the source device disappears ([#81](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/81)).
- Smoother cursor: accumulate scaled pointer position instead of dropping subpixel remainders ([#77](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/77)).
- Lower idle CPU: replace the 2ms pump poll with event-driven idle; bound the session haptic queue ([#86](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/86), [#85](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/85)).
- More reliable daemon: own the socket lifecycle, drain queued instances, bound liveness probes and teardown ([#88](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/88), [#84](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/84), [#87](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/87)).
- Cleaner startup and hardening: single activation contract for background paths plus incremental service sandboxing ([#83](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/83), [#78](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/78)).
- Correct device and config handling: Bluetooth HID udev matching, single config selection for all commands, canonical handoff comparison, doctor validation shared with USB init ([#79](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/79), [#80](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/80), [#75](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/75), [#82](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/82)).
- Packaging and release hygiene: ship the complete MIT license text, strictly validate release publicity metadata, and disable xtrace before secret handling ([#74](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/74), [#72](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/72), [#71](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/71)).

### Details

#### Bug Fixes

- Owned shutdown with bounded teardown ([#87](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/87)) (daemon) ([a7244ca](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/a7244ca2aba34e67782f454aa3b8040da8da1717))
- Terminate virtual contacts on source loss ([#81](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/81)) (proxy) ([ed7fcdb](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/ed7fcdbaf79308f1327de791a0d7fed6b1baac09))
- Event-driven idle instead of 2ms poll ([#86](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/86)) (pump) ([face21e](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/face21e0f3e95df3523bc2dc2b22600f2913254d))
- Bounded session-scoped actuator queue ([#85](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/85)) (haptics) ([62fcc79](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/62fcc791f9a8e72e3638afec6f64ef0e8eaba771))
- Accumulate scaled pointer position ([#77](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/77)) (proxy) ([1ba9b88](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/1ba9b88e0b3ca1dc1865249e20912b76a3e365f6))
- Own socket lifecycle and stale replacement ([#88](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/88)) (lock) ([af19a6e](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/af19a6e0e389c14c1984d3974dd432f4f10b4c75))
- Drain socket queue and bound liveness probes ([#84](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/84)) (lock) ([d2b0c43](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/d2b0c43de7e07e9c06c52645f86f8728c8787af4))
- Single activation contract for background paths ([#83](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/83)) (systemd) ([9e6b141](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/9e6b1416aa5ddfbce4d5af1402b6bfa04a5769af))
- Share hardware applicability validation with USB init ([#82](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/82)) (doctor) ([51cc1cb](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/51cc1cbadcee9b72c7204b3f8d2204c11aa8caab))
- Single config selection for all commands ([#80](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/80)) (config) ([b37aba8](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/b37aba854b6a91bf0ebc0e49d3dd28f1ab98b5f3))
- Match Bluetooth HID identity correctly ([#79](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/79)) (udev) ([37be95d](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/37be95d413a3f843cc3720595472d2987dd76b12))
- Incremental service sandboxing ([#78](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/78)) (systemd) ([0f37a2b](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/0f37a2b146bbf3ef9263b63d3b805635cbfad341))
- Canonical action comparison for handoffs ([#75](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/75)) (config) ([39a9445](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/39a94457daac01159161d5a9c9fc2847b0613060))
- Ship complete MIT license text ([#74](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/74)) (debian) ([4801237](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/4801237533114c78569bd847b8f7b6e25723489f))
- Strict publicity metadata validation ([#72](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/72)) (release) ([05e17b4](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/05e17b49878f315f7cee4e865416ac4e40b96fa8))
- Disable xtrace before secret handling ([#71](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/71)) (release) ([e3a3e47](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/e3a3e4777414dc4e147e3518bb3814adf8c0b2fa))

#### Documentation

- Define repository workflow and Git identity ([#89](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/89)) (agents) ([9c5e3cb](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/9c5e3cb2b9a2da02c2ea7cdc0420cb846f320721))
- Working debug-log procedure ([#73](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/73)) (debugging) ([95b086c](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/95b086c07810c650cb5c905629fcd4cf29e80a3a))

#### Tests

- Wake idle pump before fixture join ([#93](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/93)) (daemon) ([7b47b23](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/7b47b23336f4cd510db8b542a0154b1068a7fc7c))
- Hotplug attach regression coverage ([#76](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/76)) (daemon) ([55170ef](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/55170ef4ffbb151deaf14ae086f0063b0e2a5c91))

#### Refactoring

- Share action token definitions ([#92](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/92)) (tokens) ([2c49d8c](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/2c49d8c83229d7c79382e1c34fb839f9db2c584b))
- Wait for socket drain readiness ([#91](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/91)) (lock) ([8012f16](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/8012f1686fb585d03fbbed3d4edd8abd88bd3f96))
- Update contact scaling anchors in place ([#90](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/90)) (proxy) ([6025bb0](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/6025bb0f285c7affdba0f36a265b76c7013ccbcb))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.1...v0.1.2

## [0.1.1] - 2026-10-19

### Highlights

- Connect USB trackpads without waiting for the next 30-second discovery scan; device events wake attachment with bounded readiness retries ([#68](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/68)).
- Recover missing or dead enhanced sessions without restarting the daemon, while keeping failed USB setup ungrabbed ([#67](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/67)).
- Preserve native Bluetooth input until the proxy successfully grabs it; automatic driver unbinding is removed ([#66](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/66)).
- Return to native input when pointer output fails, and complete debounced mouse/key releases even when device reports stop ([#65](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/65), [#64](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/64)).
- Identify the running build through `ltd --version`, doctor output, and startup logs, including source commit and build channel.
- Diagnose installed configuration and listener state with `ltd doctor` without requiring sudo.
- Add Fedora RPM release packages and repair RPM builds; install Debian configuration as a regular file.

### Details

#### Features

- Embed source identity (build) ([c725071](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/c72507107318112b54c67ac80742fc0bac802b9e))
- Add version flags (cli) ([299fd35](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/299fd351e70c632304792398e4b7d6848a785686))
- Build release RPM, document install ([#58](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/58)) (fedora) ([e5053cb](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/e5053cba322ac6a798914962ddbbe77fe93a3618))

#### Bug Fixes

- Wake on trackpad hotplug events ([#68](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/68)) (daemon) ([3857049](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/3857049f4d5468cf7ac65bfc409c004e9910f17b))
- Retry missing and dead enhanced sessions ([#67](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/67)) (daemon) ([4006858](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/4006858986f1170d98224ddc8f1e721bf9f96b01))
- Preserve native input until proxy grabs ([#66](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/66)) (bluetooth) ([0e824aa](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/0e824aa8ced989c9035b59ea65f01aaae28feeba))
- Release grabs when output fails ([#65](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/65)) (uinput) ([506b4c4](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/506b4c44cbbac062377428a869f4d4bfe470c29c))
- Complete debounced releases during idle ([#64](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/64)) (clicks) ([a0b1b92](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/a0b1b923ed034eee8d578239141a815524d0068f))
- Diagnose installed config and listeners without sudo (doctor) ([13ab1c9](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/13ab1c907196a6541cf512c96663244234639e56))
- Repair RPM packaging and validate builds in CI (fedora) ([18d6666](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/18d66664196334e80cb318b23098b412c8c29d8f))
- Install configuration as a regular file (debian) ([f30c3b5](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/f30c3b5048b780e69b5689f6c2ba09e50bde5ecc))

#### Documentation

- Hint at .pacsave on variant switch ([#56](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/56)) (packaging) ([1c5f284](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/1c5f284ed6ecf1f2f66c3d5809f75f39d0d22d3a))
- Document AUR and Debian installation (readme) ([7a9f26a](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/7a9f26a37353fd0635949b66a3e12463b0ecd92a))

#### Miscellaneous

- Enforce release note hygiene (changelog) ([2ef0451](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/2ef0451b93e569ac7b0d3a3630990d3cb46ed922))
- Refresh description, pkgrel 2 ([#55](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/55)) (aur) ([204111d](https://github.com/aaronroquefonseca/linux-trackpad-driver/commit/204111d63e7eb21f2022fddaa2ec70d23e988fda))

Full diff: https://github.com/aaronroquefonseca/linux-trackpad-driver/compare/v0.1.0...v0.1.1

## [0.1.0] - 2026-10-17

### Bug Fixes

- Rearm cancelled pending presses (proxy)

- Stagger mixed slide buttons (proxy)

- Advertise and emit ABS_X-Y on the pointer node (proxy)

- Force-hold hysteresis across pressure dips (clicks)

- Pin extras SYN framing, trace dropped cut presses (proxy)

- Stagger cut fresh-press modifiers-first with SYN split (proxy)

- Defer cut re-press past 5ms gap floor (proxy)

- Cut force edge breaks wire under physical hold (proxy)

- Slide level never fires haptic (proxy)

- Stage slide-handoff absorption test with force staging (proxy)

- Force-held release ignores 30ms debounce, old-exact (clicks)

- Stage force edge a frame behind first, old-exact feel (clicks)

- Reselect merge, band reselect, set-compare handoff (review)

- Slide physical hold, cut/handoff gate, Cow slots (review)

- Cut skips empty, handoff adopts pulse, force-first merge (review)

- Send haptic pulses from a FIFO worker, never the pump thread (proxy)

- Evict lifted finger bits so partial lift releases the latch (clicks)

- Correct BTN_TOOL_* codes to kernel header values (proxy)

- Suppress physical BTN_LEFT chord in multi-finger clicks (proxy)

- Emit old-driver normalized touch values (60/800/800) (proxy)

- Convert UP-pulse tests to dual-sink harness (tests)

- Split virtual uinput into pointer + extras nodes (proxy)

- Emit old-service release up-pulse on release edges (haptic)

- Adopt old-driver feel semantics, document parity (clicks,proxy,config)

- Restore cursor motion with touchpad classification set (proxy)

- Resolve If2 sibling numerically, cover owner 4-iface layout (haptic)

- Prefer USB interface 1 for pump node, MT rank tiebreak only (discovery)

- Log selection reason and warn on silent-chosen attach (daemon)

- Rank hidraw selection by MT abs proof, not position (discovery)

- Pass UI_SET_*BIT as int value, not pointer (uinput)

- Same-name Ready re-attaches dead sessions (pump)

- Disconnect classification with session self-release (pump)

- Emit removals before scan loop, renumber heals (tick)

- Batched emits, fd hygiene, drop dead backends (uinput)

- Strict send with fallback, If2 actuator routing (haptic)

- NameScan resolutions never back a grab (pump)

- Numeric sort, input-having interfaces first (discovery)

- Name scan requires Trackpad name plus MT abs bits (evdev)

- Ownership-gated detach, sibling Detached ignored (proxy)

- Edge-trigger BTN_LEFT emission (proxy)

- Hook journal trace with rc and recovery command (resume)

- Self-healing suspend paths with rescan, diff, actionable errors (resume)

- Sync AUR pkgver with HEAD (r74.g4481b60) (packaging)

- Skip build artifacts in manifest check (deb)

- Review-round L2 bundle (force-click)

- Reference-hold keycodes shared across levels (force-click)

- BT presence check, Detached skew, slow re-apply, packaging honesty (resume)

- Cooldown for unreadable verify, single GET_FEATURE per pass (resume)

- One-shot re-arms HW only; clicks re-attach is tick-mediated (resume)

- Hook and daemon honor system config via LTD_CONFIG (resume)

- Review round — button/slot/gate/keycode/detach correctness (proxy)

- Driver-resolved unbind, rebind restore, retry flatten (init)

- Canonicalize device symlink for iface walk (discovery)

- Lock handoff race, help exit 0, retry loop cleanup, doc numbers (review2)

- Review notes — 0xf7 citation, pressure clamp duty, orientation negation (apple-parse)

- Ioctl dir 3, polling floor, fail-closed reconnect, transient-only retry (review)


### Continuous Integration

- Automate reviewed releases and AUR publication (#51) (release)

- Validate debian packaging in CI (deb)


### Documentation

- Prepare repository documentation for public release (#48)

- Update tier and schema section to v1 (arch)

- Rewrite CONFIG.md with Requires column (config)

- Rewrite default.toml to v1 target (config)

- Clarify cut release behavior (config)

- Explain binding timing and flat examples (config)

- Cut-physical merged, all HW-verified (coordinator)

- Slide is valid-but-silent, buttons own haptics (config)

- Force-feel merged (coordinator)

- Gesture-power merged (coordinator)

- Cover slide/spoof/transition keys (config)

- Add CONFIG.md reference from code truth (config)

- Drag+multifinger merged, all HW-verified (coordinator)

- Einval+iface merged (coordinator)

- Pump-loop merged (coordinator)

- Keys table merged (coordinator)

- Generate KEYS.md from code truth with drift pins (key-table)

- Key-coverage merged (coordinator)

- Lo status clarified, key-coverage dispatched (coordinator)

- Owner-bug wave done (coordinator)

- LO minus capture protocol, bug stays open (testing)

- Owner-bug wave dispatched (coordinator)

- Final — 16/16 merged (coordinator)

- Add RELEASING.md enable checklist (release)

- Add pre-public repo-settings checklist (repo)

- Add signed-tag release SOP (release)

- Add SECURITY.md with report policy (security)

- Add bug/feature issue templates and PR template (github)

- Add MIT and Apache-2.0 texts, README license note (license)

- Add distro quickstart, doctor checklist, troubleshooting matrix

- Owner real-trackpad session checklist (testing)

- All merged, deb settled (coordinator)

- Pr8 merged, all phase-1 settled except deb (coordinator)

- Force coexistence spec bullets (coordinator)

- Pr7/pr9/pr10/pr11 merged, status (coordinator)

- INSTALL suspend section for hook, unit, and daemon tick (resume)

- Zombie ledger, status (coordinator)

- Pr4/pr6 merged, wave-2/3 running (coordinator)

- Rb verdicts relayed (coordinator)

- Readme, pr6 reviews (coordinator)

- Add README (status, install, usage, tiers)

- Rb reviews, uinput-proxy dispatched (coordinator)

- Base-init settled, reconnect-bt rebasing (coordinator)

- Pr2 merged, wave-1 settlements (coordinator)

- Ap2 verdicts, arch pressure contract (coordinator)

- Fix verified, tier label clarified (coordinator)

- Wave-1 merges 1-3-5, ap2 reviews (coordinator)

- Wave-1 status, base-init review findings (coordinator)

- Phase-1 wave-1 dispatched (coordinator)

- Record Phase-0 single-crate decision and gaps (architecture)

- T3 research deltas, polling-posture correction (coordinator)

- Phase-0 T3 threads dispatched (coordinator)

- Research findings and tier correction (coordinator)

- Roadmap, architecture, task queue (coordinator)


### Features

- Prepare source, binary, and VCS packages (#50) (aur)

- Sectioned v1 schema with strict validation (config) [!BREAKING]

- Default transition_mode to cut (config) [!BREAKING]

- Use sparse spoof tables under [spoof] (config)

- Honor per-binding combo deadlines (proxy)

- Accept per-binding combo timing (config)

- Human-scale stagger for cut fresh-press via combo_stagger_ms (proxy)

- Slide keys, cut transition, spoof wire (proxy)

- Slide level with press handoff plus spoof pattern (clicks)

- Slide/spoof/transition schema with passthrough defaults (config)

- Real pump wiring with create-before-grab teardown (daemon)

- Real 0x53 actuator report, silent on 0 (haptic)

- Hidraw-to-eventN auto-resolution with fallback chain (evdev)

- Real UI_DEV_SETUP/CREATE, sink-ready grab gate (uinput)

- Hidraw nonblocking source via apple_parse (pump)

- Complete clickable key set (proxy)

- Map F13-F24 key actions with verified kernel codes (clicks)

- Add git-cliff config (changelog)

- Stable PKGBUILD plus nightly template (aur)

- Add inert nightly AUR workflow (release)

- Add inert tag-release workflow (release)

- Add read-only ltd doctor checklist (scan+config+socket) (cli)

- Add postinst, prerm, conffiles, README.Debian (deb)

- Add rules and install manifest (deb)

- Add control, changelog, copyright, source format (deb)

- Second-level arming, hysteresis and proxy coexistence (force-click)

- VCS PKGBUILD with Debian file-set parity (aur)

- Generic Tier-0/1 stub with mock backend (evdev)

- System-sleep hook and resume unit with packaging tests (resume)

- Ltd resume CLI entry for sleep hook and manual re-init (resume)

- Daemon resume scan with verify-or-reinit and hub re-attach (resume)

- Verified resume_usb entry with multitouch-first retry (resume)

- Evdev-grab uinput proxy with haptics and speed scaling (proxy)

- Pressure state machine with hysteresis and finger-count mapping (clicks)

- Env config, disengage restore, usb-only validation (reconnect)

- Harden reconnect path per RESEARCH section 6 (reconnect)

- Verified USB init, BT coexistence policy, resume re-init (init)

- Per-interface routing groundwork, node+bind wait (discovery)

- MT2 9-byte block parser, pressure@7, tier contract (apple-parse)

- Full TOML schema with validation and force fallback (config)

- Hidraw add rules, systemd units, install notes (udev-systemd)

- USB core-init with capped polling, BT path, run/reconnect CLI (init)


### Miscellaneous

- Fix clippy needless_update and cargo fmt (gates)

- Fill crates.io-ready package metadata (manifest)

- Audit .gitignore for rust, debian, editor artifacts (git)

- Add fmt/clippy/test workflow (ci)


### Refactoring

- Rename spoof select to actions_follow_spoof (config)


### Tests

- Retune hysteresis tests to owner tune 30-130-5

- Pin super pairing and tap-hiding across cut cycle under hold (proxy)

- Revive dead force path in shared_left, pin staged UP order (proxy)

- Add config docs drift test (config)

- Pin 2s press+move contract and actuator-stall budget (proxy)

- Scripted hidraw bytes to exact wire assertions (pump)

- Exact-wire purity net for click emissions (proxy)

- Proxy wiring for force level (force-click)

- Serialize env-touching tests via shared lock

- Add shared env lock with concurrent regression test

- Mock hidraw/evdev harness and polling-cap tests (hw-mock)


