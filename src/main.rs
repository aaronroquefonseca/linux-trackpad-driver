pub mod action_tokens;
pub mod apple_parse;
pub mod build_identity;
pub mod cli;
pub mod clicks;
pub mod config;
pub mod control;
pub mod daemon;
pub mod discovery;
pub mod display;
pub mod doctor;
pub mod evdev;
pub mod evdev_generic;
pub mod gestures;
pub mod haptic_pad;
pub mod hotplug;
#[cfg(test)]
pub mod hw_mock;
pub mod init;
pub mod lock;
pub mod proxy;
pub mod pump;
pub mod reload;
pub mod resume;
pub mod schema;
#[cfg(test)]
pub mod test_env;
pub mod touchpad;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match cli::dispatch(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("ltd: {e:#}");
            ExitCode::from(1)
        }
    }
}
