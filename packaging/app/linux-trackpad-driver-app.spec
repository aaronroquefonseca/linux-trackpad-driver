# Trackpad Studio, the optional settings app. build-rpm.sh passes the version
# from app/Cargo.toml as ltd_version.
Name:           linux-trackpad-driver-app
Version:        %{ltd_version}
Release:        1%{?dist}
Summary:        Trackpad Studio, a settings app for linux-trackpad-driver
License:        MIT OR Apache-2.0
URL:            https://github.com/aaronroquefonseca/linux-trackpad-driver
Source0:        linux-trackpad-driver-%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rustc
BuildRequires:  gcc
BuildRequires:  pkgconfig(gtk4) >= 4.14
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
Requires:       hicolor-icon-theme
Requires:       linux-trackpad-driver >= 0.1.7

%description
Shows your trackpads and changes how they click, feel and move the pointer. The
driver works without this app.

%prep
%autosetup -n linux-trackpad-driver-%{version}

%build
cd app
CARGO_TARGET_DIR=target cargo build --locked --release

%install
app/install.sh %{buildroot}

%files
%license LICENSE-MIT LICENSE-APACHE
%{_bindir}/ltd-app
%{_datadir}/applications/*.desktop
%{_datadir}/metainfo/*.metainfo.xml
%{_datadir}/icons/hicolor/*/apps/*.svg
