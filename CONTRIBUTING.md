# Contributing

Bug reports, ideas, translations and code are all welcome.

## Before you start

- **Look first:** [search the issues](https://github.com/aaronroquefonseca/linux-trackpad-driver/issues?q=is%3Aissue),
  closed ones too. If yours is already there, add what you know in a comment.
- **Bug or idea:** [open an issue](https://github.com/aaronroquefonseca/linux-trackpad-driver/issues/new/choose), one per bug or feature.
- **New feature you want to build:** open an issue first, so we can agree on how
  it should work before you spend time on it.
- **Small fix:** you can open a pull request directly.
- **Security problem:** don't open an issue. Follow [`SECURITY.md`](SECURITY.md).

## Try the latest code

A bug may already be fixed on `main`, before the next release.

- **Arch:** `yay -S linux-trackpad-driver-git linux-trackpad-driver-app-git`
  builds the driver and Trackpad Studio from the latest `main` and replaces the
  released packages. Leave out the second one if you don't want the app. Run it
  again to update, then restart the driver with
  `sudo systemctl restart linux-trackpad-driver.service`.
- **Other systems:** there are no nightly builds yet. Build
  [the driver](README.md#from-source-other-distros) or
  [the app](app/README.md#run-it-from-source) from source.

## Check your change

For the driver, in the main folder:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

If your user can write to `/dev/uinput`, one test creates a virtual device for a
moment. To leave it out, run
`cargo test -- --skip real_uinput_create_e2e_on_hardware`.

For Trackpad Studio, run the same commands in `app/`. You need the packages in
[`app/README.md`](app/README.md#run-it-from-source). `cargo run -- --demo` shows
the app with example trackpads and changes nothing.

To try the driver on your own trackpad without installing it:

```sh
cargo build && sudo systemctl stop linux-trackpad-driver.service && sudo ./target/debug/ltd run
```

Stop it with Ctrl+C. Then start the installed driver again, also if something
failed:

```sh
sudo systemctl start linux-trackpad-driver.service
```

You can also contribute without a trackpad. Say in the pull request what you
tested on real hardware and what you didn't.

## Open a pull request

- Keep it to one change, and update the docs if something works differently.
- Write the title as a [Conventional Commit](https://www.conventionalcommits.org)
  with a scope, for example `fix(haptics): keep the release buzz short`. The
  pull request is squashed into one commit with that title.
- Don't include trackpad ids, Bluetooth addresses or other personal data in logs
  and screenshots.

## Translations

[`app/README.md`](app/README.md#languages) explains how to correct a text or add
a language.

## License

By contributing, you agree that your contribution is licensed under
MIT OR Apache-2.0, like the rest of the project.
