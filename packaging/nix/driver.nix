{
  lib,
  gitMinimal,
  rustPlatform,
  rev,
}:
rustPlatform.buildRustPackage {
  pname = "linux-trackpad-driver";
  version = (lib.importTOML ../../Cargo.toml).package.version;
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../Cargo.toml
      ../../Cargo.lock
      ../../build.rs
      ../../src
      ../../tests
      ../../config
      ../../systemd
      ../../udev
      ../../LICENSE-MIT
      ../../LICENSE-APACHE
      # Fixtures read by the schema, documentation and packaging tests.
      ../../app/src/schema.json
      ../../docs
      ../../debian
      ../arch
      ../fedora
    ];
  };
  cargoLock.lockFile = ../../Cargo.lock;
  env.LTD_BUILD_COMMIT = rev;
  nativeCheckInputs = [ gitMinimal ];
  checkFlags = [ "--skip=real_uinput_create_e2e_on_hardware" ];

  postInstall = ''
    install -Dm644 -t "$out/lib/udev/rules.d" udev/*.rules
    install -Dm644 -t "$out/lib/systemd/system" systemd/*.service
    for unit in "$out"/lib/systemd/system/*.service; do
      substituteInPlace "$unit" --replace-fail /usr/bin/ltd "$out/bin/ltd"
    done
    install -Dm644 -t "$out/share/licenses/linux-trackpad-driver" LICENSE-*
  '';

  meta = {
    description = "Userspace driver for haptic trackpads on Linux";
    homepage = "https://github.com/aaronroquefonseca/linux-trackpad-driver";
    license = with lib.licenses; [
      mit
      asl20
    ];
    mainProgram = "ltd";
    platforms = lib.platforms.linux;
  };
}
