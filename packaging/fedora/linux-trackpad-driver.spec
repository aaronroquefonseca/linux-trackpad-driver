# linux-trackpad-driver.spec — Fedora/RHEL RPM packaging for `ltd`.
#
# Version policy: keep `Version:` in sync with Cargo.toml (and
# debian/changelog head; cf. packaging/release/check-version-sync.sh).
# The release process builds the tagged Source0 tarball and the binary
# RPM in .github/workflows/release-tag.yml.
#
# Source layout: this spec expects the GitHub tag archive
#   https://github.com/aaronroquefonseca/linux-trackpad-driver/archive/refs/tags/v%{version}.tar.gz
# unpacked as linux-trackpad-driver-%{version}/ (see %prep -n below).
# Local validation:
#   ./packaging/fedora/check-fedora.sh   # parse + file-list + SRPM build
# The CI Fedora job additionally builds and installs a binary RPM.

Name:           linux-trackpad-driver
Version:        0.1.14
Release:        1%{?dist}
Summary:        Force click and haptic feedback for the Apple Magic Trackpad
License:        MIT OR Apache-2.0
URL:            https://github.com/aaronroquefonseca/linux-trackpad-driver
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rustc
BuildRequires:  gcc
BuildRequires:  systemd-rpm-macros
Requires:       systemd
Suggests:       linux-trackpad-driver-app

%description
Choose how hard to press, how a click feels and what it does, with different
actions for a click and a harder force click with one to five fingers. It works
with the Apple Magic Trackpad over USB and Bluetooth. Support for other
touchpads is experimental.

Ships the ltd binary, udev rules, systemd units, a resume hook, and a system
configuration file. The service is not enabled or started at installation;
activation is an explicit administrator choice.

%prep
%autosetup -n %{name}-%{version}

%build
export LTD_BUILD_CHANNEL="${LTD_BUILD_CHANNEL:-stable}"
cargo build --locked --release

%install
install -Dm755 target/release/ltd %{buildroot}%{_bindir}/ltd
install -Dm644 config/default.toml %{buildroot}%{_sysconfdir}/%{name}/config.toml
install -Dm644 udev/99-%{name}.rules %{buildroot}%{_udevrulesdir}/99-%{name}.rules
install -Dm644 systemd/%{name}.service %{buildroot}%{_unitdir}/%{name}.service
install -Dm644 systemd/%{name}-reconnect@.service %{buildroot}%{_unitdir}/%{name}-reconnect@.service
install -Dm644 systemd/%{name}-resume.service %{buildroot}%{_unitdir}/%{name}-resume.service
install -Dm755 systemd/system-sleep/ltd-resume %{buildroot}%{_prefix}/lib/systemd/system-sleep/ltd-resume

%post
# Do not apply systemd presets during install; presets could enable units.
# potentially enabling a unit. Keep activation strictly opt-in.
if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >/dev/null 2>&1 || :
fi
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules || true
fi
echo '%{name}: units are installed disabled (see README.md).'
for file in systemd/system/linux-trackpad-driver.service \
  systemd/system/linux-trackpad-driver-reconnect@.service \
  systemd/system/linux-trackpad-driver-resume.service \
  udev/rules.d/99-linux-trackpad-driver.rules; do
  if [ -f "/etc/$file" ]; then
    echo "Warning: /etc/$file is used instead of the one in this package. 'ltd doctor' shows how to remove it."
  fi
done

%preun
# Mirror debian/prerm: removal only disables, never starts anything.
# Only the main and resume units carry [Install] sections; the reconnect@
# template has none, so it needs no disable.
%systemd_preun %{name}.service %{name}-resume.service

%postun
%systemd_postun %{name}.service %{name}-resume.service
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules || :
fi

%files
%license LICENSE-MIT LICENSE-APACHE
%{_bindir}/ltd
%config(noreplace) %{_sysconfdir}/%{name}/config.toml
%{_udevrulesdir}/99-%{name}.rules
%{_unitdir}/%{name}.service
%{_unitdir}/%{name}-reconnect@.service
%{_unitdir}/%{name}-resume.service
%{_prefix}/lib/systemd/system-sleep/ltd-resume

%changelog
* Sat Jan 02 2027 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.14-1
- You can choose an external USB or Bluetooth touchpad by its name.

* Thu Dec 31 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.13-1
- A force click that replaces the click no longer clicks a second time.

* Thu Dec 31 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.12-1
- Clicks and drags with several fingers are more consistent.

* Tue Dec 29 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.11-1
- Trackpad Studio saves changes only when you keep them.

* Mon Dec 28 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.10-1
- Configure force click transitions per finger count.

* Sun Dec 27 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.9-1
- Trackpad Studio in Spanish, Brazilian Portuguese, and Chinese.
- Trackpad Studio: a steady Actions page for every number of fingers.

* Sat Dec 26 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.8-1
- Let a force click end the click too, with a single release pulse.
- Set how quick a lift counts as one release.
- Warn about old copies in /etc that hide the packaged service.

* Fri Dec 25 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.7-1
- Smooth motion on every display, with less delay on Magic Trackpads.
- Play the release pulse of a force click when its action ends.
- Ask USB trackpads for the exact report rate, now 110 Hz.
- Tell settings apps the color of a Magic Trackpad.
- Suggest Trackpad Studio, a separate settings app.

* Thu Dec 24 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.6-1
- Smooth motion on high-refresh monitors.
- Serve several Apple trackpads at the same time.
- Apply saved settings live; add per-user and per-trackpad settings.
- Add five-finger tap and pinch actions.
- Add opt-in support for built-in touchpads, MacBooks included.
- Use a single release pulse after a force press by default.
- Add a control socket for settings apps.
- Keep the good half of a damaged report; refuse deeply nested config files.

* Wed Dec 09 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.5-1
- Keep finger-count spoofed touches continuous across spoof changes.
- Keep the virtual pointer active in tablet mode.
- Exit when the pump worker dies; retry failed haptic endpoint opens.
- Prefer the multitouch input node; report failed resume scans.

* Wed Nov 04 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.4-1
- Prevent phantom tap-to-click events from contact slot reassignment.
- Preserve contact lifetimes across hovering and report reordering.

* Tue Oct 27 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.3-1
- Complete Bluetooth bring-up, parsing, suppression, and click staging.
- Hermetic resume tick test with no host hardware scan.

* Mon Oct 19 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.2-1
- Proxy contact termination, pointer accumulation, and event-driven idle.
- Socket lifecycle, activation contract, sandboxing, and config fixes.

* Mon Oct 19 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.1-1
- Prompt hotplug attachment, session recovery, and input failure safeguards.
- Idle release completion, build identity, and packaging fixes.

* Wed Oct 14 2026 Aarón Roque Fonseca <aaronroquefonseca@gmail.com> - 0.1.0-1
- Initial Fedora packaging: ltd binary, udev rules, systemd units
  (main, reconnect@, resume, system-sleep hook), default system config.
  Units ship disabled; scriptlets reload daemon/udev only.
