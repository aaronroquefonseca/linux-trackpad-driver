//! Read-only diagnostics, deliberately separate from startup/reconnect policy.
//!
//! Config *selection* is shared with startup
//! ([`crate::config::select_config_source_with_installed`]): explicit `-c` wins, else
//! nonempty `$LTD_CONFIG`, else the installed system file. Doctor always
//! reports the selected on-disk file (or the missing path it fell back
//! from), never the daemon's in-memory config. The per-user file that the
//! daemon layers on top is checked separately ([`user_config_report`]).

use std::{io, path::Path};

use anyhow::{Context, Result};

use crate::config::{self, Config, PadId};
use crate::{init, reload};

const UNIX_TABLE: &str = "/proc/net/unix";

/// Check the selected on-disk config, not the daemon's in-memory config.
/// The selection matrix is the shared [`config::select_config_source_with_installed`];
/// only the read/validate wrapper differs from startup loading.
///
/// Beyond syntax/range validity ([`Config::validate`]), this applies the
/// shared USB hardware-applicability gate
/// ([`init::check_usb_polling_usable`], via the doctor-facing
/// [`init::validate_config_for_usb`] wrapper; USB startup shares the same
/// predicate via [`crate::daemon::validate_polling_rate`] /
/// [`init::polling_report`]):
/// polling below the device floor fails here exactly as it fails init, so
/// doctor can no longer bless a config USB init would reject. `Ok` carries
/// semantic warnings (effectively unreachable thresholds) that do not fail
/// validation.
pub fn check_config(explicit: Option<&str>) -> (String, Result<Vec<String>>) {
    check_config_with(
        explicit,
        config::config_path_from_env().as_deref(),
        config::SYSTEM_CONFIG_PATH,
        config::read_config_text,
    )
}

fn check_config_with(
    explicit: Option<&str>,
    env: Option<&str>,
    installed: &str,
    read: impl FnOnce(&str) -> io::Result<Option<String>>,
) -> (String, Result<Vec<String>>) {
    // Shared selection matrix with startup loading: explicit `-c` wins,
    // else nonempty `$LTD_CONFIG`, else the installed system file.
    let selected = config::select_config_source_with_installed(explicit, env, installed);
    let path = selected.path.as_str();
    match read(path) {
        Ok(None) if selected.kind != config::ConfigSourceKind::Explicit => (
            config::fallback_config_source(path, selected.kind),
            init::validate_config_for_usb(&Config::default()),
        ),
        text => {
            let result = (|| {
                let text = text
                    .with_context(|| format!("reading config '{path}'"))?
                    .with_context(|| format!("config '{path}' does not exist"))?;
                let cfg =
                    Config::parse(&text).with_context(|| format!("parsing config '{path}'"))?;
                init::validate_config_for_usb(&cfg)
            })();
            (config::loaded_config_source(path), result)
        }
    }
}

/// The files a package installs that a copy of the same name in `/etc` hides:
/// folder in `/etc`, folder of the package, name.
const PACKAGED: [(&str, &str, &str); 4] = [
    (UNITS_ETC, UNITS_LIB, "linux-trackpad-driver.service"),
    (
        UNITS_ETC,
        UNITS_LIB,
        "linux-trackpad-driver-reconnect@.service",
    ),
    (UNITS_ETC, UNITS_LIB, "linux-trackpad-driver-resume.service"),
    (
        "etc/udev/rules.d",
        "usr/lib/udev/rules.d",
        "99-linux-trackpad-driver.rules",
    ),
];
const UNITS_ETC: &str = "etc/systemd/system";
const UNITS_LIB: &str = "usr/lib/systemd/system";

/// Warn about copies in `/etc`, as the manual install made them up to 0.1.7.
/// Updates never reach them. `root` is `/` outside of tests.
pub fn hidden_files_report(root: &Path) -> String {
    let hidden: Vec<_> = PACKAGED
        .iter()
        .filter(|(etc, lib, name)| {
            let [copy, packaged] = [etc, lib].map(|dir| root.join(dir).join(name));
            // Not a mask, which links to /dev/null, or a link to the same file.
            copy.is_file()
                && packaged.is_file()
                && copy.canonicalize().ok() != packaged.canonicalize().ok()
        })
        .collect();
    if hidden.is_empty() {
        return String::new();
    }
    let mut report = String::new();
    let mut remove = "sudo rm".to_string();
    for (etc, lib, name) in &hidden {
        report.push_str(&format!(
            "[warn] /{etc}/{name} is used instead of the one in /{lib}, so updates do not change it\n"
        ));
        remove.push_str(&format!(" /{etc}/{name}"));
    }
    report.push_str(&format!(
        "       unless you want your own version, remove it:\n         {remove}\n"
    ));
    let is_hidden = |dir| hidden.iter().any(|file| file.0 == dir);
    if is_hidden(UNITS_ETC) {
        report.push_str("         sudo systemctl daemon-reload\n");
    }
    if hidden.contains(&&PACKAGED[0]) {
        report.push_str("         sudo systemctl reenable linux-trackpad-driver.service\n");
        report.push_str("         sudo systemctl restart linux-trackpad-driver.service\n");
    }
    if is_hidden(PACKAGED[3].0) {
        report.push_str("         sudo udevadm control --reload-rules\n");
    }
    report
}

/// Report the per-user file: which one applies, whether it is valid, and
/// warnings about the settings it produces together with the system file.
/// An ordinary user checks their own file; root checks the active user's.
/// Also returns the combined settings when that file is valid.
pub fn user_config_report(explicit: Option<&str>) -> (String, bool, Option<Config>) {
    if config::selected_config_source(explicit).kind != config::ConfigSourceKind::Installed {
        let line = "[..] user config not used: -c or LTD_CONFIG selects a single file\n";
        return (line.into(), true, None);
    }
    let active = reload::active_uid();
    let own = unsafe { libc::geteuid() };
    let Some(uid) = (if own == 0 { active } else { Some(own) }) else {
        let line = "[..] user config not used: no ordinary user is active on seat0\n";
        return (line.into(), true, None);
    };
    let (wake, _) = std::sync::mpsc::sync_channel(1);
    let read = reload::watch_user(uid, wake)
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap_or_else(|_| Err("no answer from the home directory".into()));
    let system = config::read_config_text(config::SYSTEM_CONFIG_PATH);
    let system = match system.map(|text| text.map(|text| reload::parse_layer(&text)).transpose()) {
        Ok(Ok(system)) => system,
        // The config line above reports why.
        _ => {
            let label = reload::user_label(uid);
            let line =
                format!("[..] user config not checked, fix the system file first: {label}\n");
            return (line, true, None);
        }
    };
    render_user_config(uid, active == Some(uid), read, system.as_ref())
}

fn render_user_config(
    uid: u32,
    in_use: bool,
    read: reload::FileRead,
    system: Option<&toml::Table>,
) -> (String, bool, Option<Config>) {
    let label = reload::user_label(uid);
    let checked = match read {
        Ok(None) => return (format!("[..] no user config: {label}\n"), true, None),
        Ok(Some(text)) => reload::parse_user_layer(&text, system).map(|(user, merged)| {
            let mut warnings = init::usb_applicability_warnings(&merged);
            if user.contains_key("device") {
                warnings.push("[device] is ignored, set it in the system file".into());
            }
            (warnings, merged)
        }),
        Err(reason) => Err(anyhow::Error::msg(reason)),
    };
    match checked {
        Ok((warnings, merged)) => {
            let state = if in_use {
                "overrides the system file, unless the service sets LTD_CONFIG"
            } else {
                "applies only while this user is active on seat0"
            };
            let mut report = format!("[ok] user config valid ({label}); {state}\n");
            for warning in warnings {
                report.push_str(&format!("[warn] user config: {warning}\n"));
            }
            (report, true, Some(merged))
        }
        Err(e) => (
            format!("[FAIL] user config invalid ({label}): {e:#}\n"),
            false,
            None,
        ),
    }
}

/// The ids of the connected trackpads and which `[[trackpad]]` sections are
/// about them. `built_in` touchpads are listed elsewhere, with their names.
pub fn trackpad_sections_report(
    cfg: Option<&Config>,
    apple: &[PadId],
    built_in: &[PadId],
) -> String {
    let sections = cfg.map(Config::trackpad_ids).unwrap_or_default();
    let mut pads: Vec<&PadId> = Vec::new();
    for pad in apple {
        // Every USB interface of a trackpad has the same ids.
        if !pads.contains(&pad) {
            pads.push(pad);
        }
    }
    let apple_count = pads.len();
    let is_named = |pad: &&PadId| sections.iter().any(|ids| pad.is_in(ids));
    pads.extend(built_in.iter().filter(is_named));

    let mut report = String::new();
    for (index, pad) in pads.iter().enumerate() {
        report.push_str(&format!("[..] trackpad {:?}", pad.name));
        if let Some(id) = &pad.hardware {
            report.push_str(&format!(", id {id:?}"));
        }
        let own: Vec<_> = sections.iter().filter(|ids| pad.is_in(ids)).collect();
        report.push_str(&if own.is_empty() {
            ": shared settings\n".to_string()
        } else {
            format!(": settings of its own, from [[trackpad]] id = {own:?}\n")
        });
        // A built-in touchpad has thresholds in `[touchpad]` instead.
        if let Some(cfg) = cfg.filter(|_| index < apple_count && !own.is_empty()) {
            for warning in init::usb_applicability_warnings(&cfg.for_trackpad(pad)) {
                report.push_str(&format!("[warn] on this trackpad: {warning}\n"));
            }
        }
    }
    for ids in &sections {
        if !pads.iter().any(|pad| pad.is_in(ids)) {
            report.push_str(&format!(
                "[..] [[trackpad]] id = {ids:?}: not connected now\n"
            ));
        }
    }
    report
}

/// A kernel-table observation, never an authenticated daemon health check.
#[derive(Debug, PartialEq, Eq)]
pub enum SocketStatus {
    Listening,
    NotObserved,
    Unknown(String),
}

pub fn socket_status(path: &str) -> SocketStatus {
    socket_status_from_table(path, std::fs::read_to_string(UNIX_TABLE))
}

fn socket_status_from_table(path: &str, table: io::Result<String>) -> SocketStatus {
    if !Path::new(path).is_absolute() || path.contains(['\n', '\r', '\0']) {
        return SocketStatus::Unknown("requires an absolute, single-line filesystem path".into());
    }
    match table {
        Ok(table) => match listening_in_table(path, &table) {
            Ok(true) => SocketStatus::Listening,
            Ok(false) => SocketStatus::NotObserved,
            Err(e) => SocketStatus::Unknown(format!("{UNIX_TABLE}: {e}")),
        },
        Err(e) => SocketStatus::Unknown(format!("cannot read {UNIX_TABLE}: {e}")),
    }
}

fn listening_in_table(path: &str, table: &str) -> Result<bool> {
    let mut lines = table.split_terminator('\n');
    anyhow::ensure!(
        lines
            .next()
            .map(|h| h.split_ascii_whitespace().collect::<Vec<_>>())
            == Some(vec![
                "Num", "RefCount", "Protocol", "Flags", "Type", "St", "Inode", "Path"
            ]),
        "unrecognized header"
    );
    anyhow::ensure!(table.ends_with('\n'), "truncated table");
    let mut found = false;
    for line in lines {
        let mut rest = line;
        let mut fields = [""; 7];
        for field in &mut fields {
            rest = rest.trim_start_matches([' ', '\t']);
            let end = rest.find([' ', '\t']).unwrap_or(rest.len());
            *field = &rest[..end];
            rest = &rest[end..];
            anyhow::ensure!(!field.is_empty(), "incomplete socket row");
        }
        // The kernel emits one separating space, then the pathname verbatim.
        // Do not split/trim the pathname: embedded and trailing spaces matter.
        let name = if rest.is_empty() {
            ""
        } else {
            rest.strip_prefix(' ')
                .context("invalid pathname separator")?
        };
        let number = fields[0]
            .strip_suffix(':')
            .context("invalid socket number")?;
        u64::from_str_radix(number, 16).context("invalid socket number")?;
        u64::from_str_radix(fields[1], 16).context("invalid reference count")?;
        let protocol = u32::from_str_radix(fields[2], 16).context("invalid protocol")?;
        let flags = u32::from_str_radix(fields[3], 16).context("invalid flags")?;
        let kind = u16::from_str_radix(fields[4], 16).context("invalid socket type")?;
        let state = u8::from_str_radix(fields[5], 16).context("invalid socket state")?;
        fields[6].parse::<u64>().context("invalid inode")?;
        // Linux net/unix/af_unix.c: unix_seq_show exposes TCP_LISTEN as
        // __SO_ACCEPTCON (0x10000); SOCK_STREAM=1, SS_UNCONNECTED=1.
        found |= name == path && protocol == 0 && flags & 0x10000 != 0 && kind == 1 && state == 1;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_that_hide_packaged_files_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let put = |path: String| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        };
        // Installed by hand only, then packaged only.
        for file in &PACKAGED {
            put(format!("{}/{}", file.0, file.2));
        }
        assert_eq!(hidden_files_report(root), "");
        std::fs::remove_dir_all(root.join("etc")).unwrap();
        for file in &PACKAGED {
            put(format!("{}/{}", file.1, file.2));
        }
        assert_eq!(hidden_files_report(root), "");

        // A mask and a link to the packaged file are no copies.
        let units = root.join(UNITS_ETC);
        std::fs::create_dir_all(&units).unwrap();
        let main = units.join(PACKAGED[0].2);
        for target in ["/dev/null".into(), root.join(UNITS_LIB).join(PACKAGED[0].2)] {
            std::os::unix::fs::symlink(target, &main).unwrap();
            assert_eq!(hidden_files_report(root), "");
            std::fs::remove_file(&main).unwrap();
        }

        put(format!("{UNITS_ETC}/{}", PACKAGED[1].2));
        let report = hidden_files_report(root);
        assert_eq!(report.matches("[warn]").count(), 1);
        assert!(report.contains("daemon-reload") && !report.contains("restart"));
        put(format!("{UNITS_ETC}/{}", PACKAGED[0].2));
        put(format!("{}/{}", PACKAGED[3].0, PACKAGED[3].2));
        let report = hidden_files_report(root);
        assert_eq!(report.matches("[warn]").count(), 3);
        assert!(report.contains(
            "sudo rm /etc/systemd/system/linux-trackpad-driver.service \
             /etc/systemd/system/linux-trackpad-driver-reconnect@.service \
             /etc/udev/rules.d/99-linux-trackpad-driver.rules\n"
        ));
        for command in ["reenable", "restart", "--reload-rules"] {
            assert!(report.contains(command), "{command}");
        }
    }

    #[test]
    fn trackpads_are_listed_with_their_ids_and_sections() {
        let pad = |hardware: Option<&str>, name: &str| PadId {
            hardware: hardware.map(str::to_string),
            name: name.to_string(),
        };
        let cfg = Config::parse(
            "schema_version = 1\n[[trackpad]]\nid = [\"SER1\", \"x\"]\nclick.sensitivity = 255\n\
             [[trackpad]]\nid = \"Built in\"\nclick.sensitivity = 255\n[[trackpad]]\nid = \"gone\"",
        )
        .unwrap();
        // Two USB interfaces of one trackpad, and a second trackpad.
        let first = pad(Some("ser1"), "Magic");
        let apple = [first.clone(), first, pad(Some("ser2"), "Magic")];
        let built_in = [pad(None, "Built in"), pad(None, "Unnamed")];
        assert_eq!(
            trackpad_sections_report(Some(&cfg), &apple, &built_in),
            "[..] trackpad \"Magic\", id \"ser1\": settings of its own, \
             from [[trackpad]] id = [[\"SER1\", \"x\"]]\n\
             [warn] on this trackpad: [click] sensitivity 255 above nominal device max 253 \
             (arbitrary units 0..=253; press may never fire)\n\
             [..] trackpad \"Magic\", id \"ser2\": shared settings\n\
             [..] trackpad \"Built in\": settings of its own, \
             from [[trackpad]] id = [[\"Built in\"]]\n\
             [..] [[trackpad]] id = [\"gone\"]: not connected now\n"
        );
        assert_eq!(trackpad_sections_report(None, &[], &built_in), "");
    }

    const HEADER: &str = "Num       RefCount Protocol Flags    Type St Inode Path\n";

    fn row(flags: &str, kind: &str, state: &str, name: &str) -> String {
        format!("0000000032fac27a: 00000002 00000000 {flags} {kind} {state} 18153423 {name}\n")
    }

    #[test]
    fn doctor_socket_requires_exact_listener_not_connected_queued_or_prefix() {
        let path = "/tmp/driver socket.sock ";
        for (flags, kind, state) in [
            ("00000000", "0001", "01"), // bound, not listening
            ("00000000", "0001", "02"), // queued
            ("00000000", "0001", "03"), // connected
            ("00010000", "0002", "01"), // datagram
            ("00010000", "0005", "01"), // seqpacket listener
            ("00010000", "0001", "03"), // wrong state
        ] {
            let table = format!("{HEADER}{}", row(flags, kind, state, path));
            assert!(!listening_in_table(path, &table).unwrap());
        }
        let listener = row("00010000", "0001", "01", path);
        let table = format!("{HEADER}{listener}");
        assert!(listening_in_table(path, &table).unwrap());
        for other in [
            "/tmp/driver",
            "/tmp/driver socket.sock",
            "/tmp/driver socket.sock extra",
        ] {
            assert!(!listening_in_table(other, &table).unwrap());
        }
        // A matching listener can coexist with rows for accepted/queued peers.
        let table = format!(
            "{HEADER}{}{listener}{}",
            row("00000000", "0001", "02", path),
            row("00000000", "0001", "03", path)
        );
        assert!(listening_in_table(path, &table).unwrap());
        assert!(!listening_in_table(path, HEADER).unwrap());
        assert!(!listening_in_table(
            path,
            &format!("{HEADER}0000: 00000002 00000000 00000000 0001 03 123\n")
        )
        .unwrap());
    }

    #[test]
    fn doctor_socket_unavailable_or_malformed_is_unknown_even_after_a_match() {
        for kind in [io::ErrorKind::NotFound, io::ErrorKind::PermissionDenied] {
            assert!(matches!(
                socket_status_from_table("/sock", Err(io::Error::from(kind))),
                SocketStatus::Unknown(_)
            ));
        }
        let good = row("00010000", "0001", "01", "/sock");
        for table in [
            String::new(),
            "wrong header\n".into(),
            format!("{HEADER}incomplete\n"),
            format!("{HEADER}{good}malformed\n"),
            format!("{HEADER}{}", good.trim_end()),
            format!("{HEADER}0000: 2 0 invalid 0001 01 1 /sock\n"),
            format!("{HEADER}0000: 2 0 00010000 0001 01 invalid /sock\n"),
        ] {
            assert!(matches!(
                socket_status_from_table("/sock", Ok(table)),
                SocketStatus::Unknown(_)
            ));
        }
        for path in [
            "",
            "relative.sock",
            "@abstract",
            "/sock\nname",
            "/sock\0name",
        ] {
            assert!(matches!(
                socket_status_from_table(path, Ok(HEADER.into())),
                SocketStatus::Unknown(_)
            ));
        }
    }

    #[test]
    fn doctor_socket_fixture_is_read_only_without_connect_permission() {
        use std::os::unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("driver socket.sock");
        let path = path.to_str().unwrap();
        assert_eq!(socket_status(path), SocketStatus::NotObserved);
        std::fs::write(path, "stale non-socket file").unwrap();
        assert_eq!(socket_status(path), SocketStatus::NotObserved);
        std::fs::remove_file(path).unwrap();
        let listener = UnixListener::bind(path).unwrap();
        listener.set_nonblocking(true).unwrap();
        for mode in [0o600, 0o000] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            if mode == 0 && unsafe { libc::geteuid() } != 0 {
                assert_eq!(
                    UnixStream::connect(path).unwrap_err().kind(),
                    io::ErrorKind::PermissionDenied
                );
            }
            for _ in 0..16 {
                assert_eq!(socket_status(path), SocketStatus::Listening);
            }
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                mode
            );
        }
        drop(listener);
        assert!(Path::new(path).exists()); // stale socket inode remains
        assert_eq!(socket_status(path), SocketStatus::NotObserved);
    }

    #[test]
    fn doctor_config_precedence_and_on_disk_labels() {
        for (explicit, env, expected) in [
            (Some("explicit"), Some("env"), "explicit"),
            (Some("explicit"), None, "explicit"),
            (None, Some("env"), "env"),
            (None, Some(""), "installed"),
            (None, None, "installed"),
        ] {
            let (source, result) = check_config_with(explicit, env, "installed", |path| {
                assert_eq!(path, expected);
                Ok(Some("schema_version = 1\n".into()))
            });
            result.unwrap();
            assert_eq!(source, format!("{expected}; on disk"));
        }
    }

    #[test]
    fn startup_loading_and_doctor_share_selection_and_sources() {
        // Same inputs must select the same file and report the same source
        // in startup loading and doctor (finding #17: no per-command drift).
        for (explicit, env) in [
            (Some("explicit"), Some("env")),
            (Some("explicit"), None),
            (None, Some("env")),
            (None, Some("")),
            (None, None),
        ] {
            let selected = config::select_config_source_with_installed(explicit, env, "installed");
            let (source, result) = check_config_with(explicit, env, "installed", |path| {
                assert_eq!(path, selected.path);
                Ok(Some("schema_version = 1\n".into()))
            });
            result.unwrap();
            assert_eq!(source, config::loaded_config_source(&selected.path));
        }
        // Missing-file fallback reports identical defaults sources.
        for (env, kind) in [
            (Some("env"), config::ConfigSourceKind::Env),
            (None, config::ConfigSourceKind::Installed),
        ] {
            let selected = config::select_config_source_with_installed(None, env, "installed");
            assert_eq!(selected.kind, kind);
            let (source, result) = check_config_with(None, env, "installed", |path| {
                assert_eq!(path, selected.path);
                Ok(None)
            });
            result.unwrap();
            assert_eq!(
                source,
                config::fallback_config_source(&selected.path, selected.kind)
            );
            let (cfg, loader_source) = config::load_selected_config_with_installed(
                None,
                env,
                "/nonexistent-ltd-installed-xyz.toml",
            )
            .unwrap();
            assert_eq!(cfg, Config::default());
            assert!(loader_source.starts_with("<built-in defaults>"));
        }
    }

    #[test]
    fn doctor_config_missing_fallback_names_actual_defaults_and_reason() {
        for (env, selection, path) in [
            (Some("env"), "LTD_CONFIG", "env"),
            (None, "installed", "installed"),
        ] {
            let (source, result) = check_config_with(None, env, "installed", |p| {
                assert_eq!(p, path);
                Ok(None)
            });
            result.unwrap();
            assert_eq!(
                source,
                format!("<built-in defaults>; {selection} config missing: {path}")
            );
        }
        let (source, result) =
            check_config_with(Some("explicit"), Some("env"), "installed", |_| Ok(None));
        assert!(result.is_err());
        assert_eq!(source, "explicit; on disk");
    }

    #[test]
    fn doctor_config_selected_invalid_or_unreadable_never_falls_back() {
        for (explicit, env) in [
            (Some("selected"), Some("env")),
            (None, Some("selected")),
            (None, None),
        ] {
            for text in [
                "bad TOML",
                "schema_version = 1\n[device]\npolling_rate = 0\n",
            ] {
                let (source, result) =
                    check_config_with(explicit, env, "selected", |_| Ok(Some(text.into())));
                assert!(result.is_err());
                assert_eq!(source, "selected; on disk");
            }
            let (source, result) = check_config_with(explicit, env, "selected", |_| {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            });
            assert_eq!(
                result
                    .unwrap_err()
                    .downcast_ref::<io::Error>()
                    .unwrap()
                    .kind(),
                io::ErrorKind::PermissionDenied
            );
            assert_eq!(source, "selected; on disk");
        }
    }

    #[test]
    fn doctor_rejects_below_floor_polling_like_init() {
        // Finding #16: polling 1..=15 is syntax-valid but must fail doctor,
        // exactly as it fails USB init.
        for hz in [1u32, 5, 15] {
            let text = format!("schema_version = 1\n[device]\npolling_rate = {hz}\n");
            let (source, result) =
                check_config_with(None, None, "selected", |_| Ok(Some(text.clone())));
            let err = result.unwrap_err().to_string();
            assert!(err.contains("USB hardware"), "{hz}: {err}");
            assert_eq!(source, "selected; on disk");
            assert!(crate::init::polling_report(hz).is_err());
        }
        for hz in [16u32, 60, 110] {
            let text = format!("schema_version = 1\n[device]\npolling_rate = {hz}\n");
            let (source, result) =
                check_config_with(None, None, "selected", |_| Ok(Some(text.clone())));
            let warnings = result.unwrap();
            assert!(warnings.is_empty(), "{hz}: {warnings:?}");
            assert_eq!(source, "selected; on disk");
            assert!(crate::init::polling_report(hz).is_ok());
        }
    }

    #[test]
    fn doctor_warns_unreachable_thresholds_without_failing() {
        let (source, result) = check_config_with(None, None, "selected", |_| {
            Ok(Some(
                "schema_version = 1\n[click]\nsensitivity = 255\n".into(),
            ))
        });
        let warnings = result.unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("sensitivity"), "{}", warnings[0]);
        assert_eq!(source, "selected; on disk");

        let (_, result) = check_config_with(None, None, "selected", |_| {
            Ok(Some(
                "schema_version = 1\n[force]\nforce_offset = 230\n".into(),
            ))
        });
        let warnings = result.unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("[force]"), "{}", warnings[0]);

        // Built-in defaults stay silent.
        let (_, result) = check_config_with(None, None, "installed", |_| Ok(None));
        assert!(result.unwrap().is_empty());
    }

    #[test]
    fn doctor_reports_the_user_file() {
        let system = reload::parse_layer("schema_version = 1\n[click]\nsensitivity = 60\n").ok();
        let render = |in_use, read| {
            let (report, ok, merged) = render_user_config(1000, in_use, read, system.as_ref());
            assert!(merged.is_none_or(|cfg| ok && cfg.click.sensitivity == 60));
            (report, ok)
        };
        let text = |body: &str| Ok(Some(format!("schema_version = 1\n{body}")));

        let (report, ok) = render(true, Ok(None));
        assert!(ok && report.starts_with("[..] no user config: ~/.config/"));
        let (report, ok) = render(true, text(""));
        assert!(
            ok && report.contains("overrides the system file, unless the service sets LTD_CONFIG")
        );
        let (report, ok) = render(false, text("[device]\npolling_rate = 90"));
        assert!(ok && report.contains("only while this user is active"));
        assert!(report.contains("[warn] user config: [device] is ignored"));
        // Warnings judge both files together: 60 + 200 can never fire.
        let (report, ok) = render(true, text("[force]\nforce_offset = 200"));
        assert!(ok && report.contains("[warn] user config: [force] threshold 260"));
        // The user sees the details the journal leaves out.
        let (report, ok) = render(true, text("[pointer]\nsped = 5"));
        assert!(!ok && report.contains("sped"), "{report}");
        let (report, ok) = render(true, Err("Permission denied".into()));
        assert!(!ok && report.contains("Permission denied"));
    }

    #[test]
    fn doctor_config_real_files_and_dangling_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("config.toml");
        let installed = installed.to_str().unwrap();
        let (source, result) = check_config_with(None, None, installed, config::read_config_text);
        result.unwrap();
        assert!(source.starts_with("<built-in defaults>"));
        std::fs::write(installed, "schema_version = 1\n").unwrap();
        let (source, result) = check_config_with(None, None, installed, config::read_config_text);
        result.unwrap();
        assert_eq!(source, format!("{installed}; on disk"));
        std::fs::remove_file(installed).unwrap();
        std::os::unix::fs::symlink(dir.path().join("missing"), installed).unwrap();
        let (source, result) = check_config_with(None, None, installed, config::read_config_text);
        assert!(result.is_err());
        assert_eq!(source, format!("{installed}; on disk"));
        std::fs::remove_file(installed).unwrap();
        std::fs::create_dir(installed).unwrap();
        assert!(
            check_config_with(None, None, installed, config::read_config_text)
                .1
                .is_err()
        );
    }
}
