{
  lib,
  rustPlatform,
  pkg-config,
  wrapGAppsHook4,
  gtk4,
  libadwaita,
  makeFontsConf,
  dejavu_fonts,
}:
rustPlatform.buildRustPackage {
  pname = "linux-trackpad-driver-app";
  version = (lib.importTOML ../../app/Cargo.toml).package.version;
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../app/Cargo.toml
      ../../app/Cargo.lock
      ../../app/src
      ../../app/lang
      ../../app/data
      ../../config/default.toml
      ../../LICENSE-MIT
      ../../LICENSE-APACHE
    ];
  };
  sourceRoot = "source/app";
  cargoLock.lockFile = ../../app/Cargo.lock;
  nativeBuildInputs = [
    pkg-config
    wrapGAppsHook4
  ];
  buildInputs = [
    gtk4
    libadwaita
  ];

  # Give the drawing tests a font and a writable cache in the build sandbox.
  preCheck = ''
    export FONTCONFIG_FILE=${makeFontsConf { fontDirectories = [ dejavu_fonts ]; }}
    export XDG_CACHE_HOME="$TMPDIR"
  '';

  postInstall = ''
    id=io.github.aaronroquefonseca.LinuxTrackpadDriver
    install -Dm644 -t "$out/share/applications" "data/$id.desktop"
    install -Dm644 -t "$out/share/metainfo" "data/$id.metainfo.xml"
    install -Dm644 -t "$out/share/icons/hicolor/scalable/apps" "data/$id.svg"
    install -Dm644 -t "$out/share/icons/hicolor/symbolic/apps" "data/$id-symbolic.svg"
    install -Dm644 -t "$out/share/licenses/linux-trackpad-driver-app" ../LICENSE-*
  '';

  meta = {
    description = "Trackpad Studio settings app for linux-trackpad-driver";
    homepage = "https://github.com/aaronroquefonseca/linux-trackpad-driver";
    license = with lib.licenses; [
      mit
      asl20
    ];
    mainProgram = "ltd-app";
    platforms = lib.platforms.linux;
  };
}
