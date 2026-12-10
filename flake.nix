{
  description = "Horizon: Minecraft Java Edition 26.3 rewritten in Rust";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    let
      linuxSystems = [ "x86_64-linux" "aarch64-linux" ];
      systems = linuxSystems ++ [ "aarch64-darwin" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      forLinuxSystems = f: nixpkgs.lib.genAttrs linuxSystems (system: f nixpkgs.legacyPackages.${system});

      version = "0-unstable-${builtins.substring 0 8 (self.lastModifiedDate or "19700101")}";
      gamePackages = pkgs:
        let
          call = pkgs.lib.callPackageWith (pkgs // packages // { inherit version; });
          packages = {
            horizon-engine = call ./nix/horizon-engine.nix { };
            horizon-server = call ./nix/horizon-server.nix { };
            horizon-prepare = call ./nix/horizon-prepare.nix { };
            horizon-client = call ./nix/horizon-client.nix { };
            horizon-cli = call ./nix/horizon-cli.nix { };
            horizon-assets = call ./nix/horizon-assets.nix { };
          };
        in packages;
    in {
      packages = forAllSystems (pkgs: gamePackages pkgs // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux (
        let
          version = "0.2.0";
          pname = "horizon-launcher";

          unwrapped = pkgs.rustPlatform.buildRustPackage {
            pname = "${pname}-unwrapped";
            inherit version;

            src = self;
            cargoRoot = "launcher";
            buildAndTestSubdir = "launcher";
            cargoLock = {
              lockFile = ./launcher/Cargo.lock;
            };

            nativeBuildInputs = with pkgs; [
              pkg-config
              rustPlatform.cargoSetupHook
              rustPlatform.bindgenHook
            ];

            buildInputs = with pkgs; [
              libxkbcommon
              wayland
              libx11
              libxcb
              fontconfig
              vulkan-loader
              alsa-lib
              openssl
              sqlite
            ];

            doCheck = false;

            RUSTFLAGS = "-C target-cpu=native";
            CARGO_PROFILE_RELEASE_LTO = "thin";
            CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "1";
          };

          desktopItem = pkgs.makeDesktopItem {
            name = pname;
            desktopName = "Horizon";
            genericName = "Game launcher";
            comment = "Install, prepare and play Horizon, Minecraft: Java Edition rewritten in Rust";
            exec = pname;
            icon = "horizon";
            categories = [ "Game" ];
            startupWMClass = "horizon-launcher";
            keywords = [ "minecraft" "game" "horizon" "launcher" ];
          };

          horizonLauncher = pkgs.buildFHSEnv {
            inherit pname version;

            targetPkgs = pkgs: with pkgs; [
              vulkan-loader
              libglvnd
              wayland
              wayland-protocols
              libxkbcommon
              libx11
              libxcb
              libxcursor
              libxext
              libxi
              libxrandr
              libxrender
              libxxf86vm

              udev
              udev.dev
              alsa-lib
              alsa-lib.dev
              pulseaudio

              fontconfig
              freetype
              dbus
              xdg-utils
              procps
              shared-mime-info

              zlib
              libxtst
              libsecret
              openssl
              sqlite

              gamemode
              mangohud

              gcc
              glibc.dev
              pkg-config
              cmake
              ninja
            ];

            runScript = "${unwrapped}/bin/horizon-launcher";

            profile = ''
              export HORIZON_LAUNCHER_NO_SELF_UPDATE=1
              export HORIZON_LAUNCHER_DESKTOP_EXEC="''${HORIZON_LAUNCHER_DESKTOP_EXEC:-${pname}}"
              export PKG_CONFIG_PATH="/usr/lib/pkgconfig:/usr/share/pkgconfig:''${PKG_CONFIG_PATH:-}"
              export WINEDLLOVERRIDES="winemenubuilder.exe=d"
              export MANGOHUD=1
            '';

            extraInstallCommands = ''
              install -Dm444 ${desktopItem}/share/applications/${pname}.desktop -t $out/share/applications
              if [ -d ${./packaging/icons/hicolor} ]; then
                mkdir -p $out/share/icons/hicolor
                cp -r ${./packaging/icons/hicolor}/. $out/share/icons/hicolor/
              fi
              install -Dm444 ${./packaging/horizon.metainfo.xml} -t $out/share/metainfo || true
            '';

            passthru = { inherit unwrapped; };

            meta = with pkgs.lib; {
              description = "Launcher for Horizon, Minecraft: Java Edition rewritten in Rust";
              homepage = "https://playhorizon.dev";
              license = licenses.lgpl3Plus;
              platforms = [ "x86_64-linux" "aarch64-linux" ];
              mainProgram = pname;
              maintainers = [ ];
            };
          };
        in {
          horizon-launcher = horizonLauncher;
          default = horizonLauncher;
        })
      );

      overlays.default = final: prev: {
        horizon-launcher = self.packages.${final.stdenv.hostPlatform.system}.horizon-launcher;
      } // gamePackages final;

      nixosModules = {
        horizon-server = import ./nix/module.nix { inherit self; };
        horizon-client = import ./nix/client-module.nix { inherit self; };
        default = self.nixosModules.horizon-server;
      };

      checks = forAllSystems (pkgs: {
        inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) horizon-server horizon-prepare;
      } // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
        nixos-module = pkgs.testers.runNixOSTest (import ./nix/tests/server.nix { inherit self; });
        nixos-client = pkgs.testers.runNixOSTest (import ./nix/tests/client.nix { inherit self; });
      });

      devShells = forLinuxSystems (pkgs: {
        default = pkgs.mkShell {
          nativeBuildInputs = with pkgs; [
            coreutils
            findutils
            gnused
            gnugrep
            pkg-config
            rustc
            cargo
            clippy
            rustfmt
            rust-analyzer
            clang
            mold
            lld
            python3
            cmake
            ninja
            just
          ];
          buildInputs = with pkgs; [
            libxkbcommon
            wayland
            wayland-protocols
            vulkan-loader
            vulkan-headers
            vulkan-validation-layers
            fontconfig
            freetype
            alsa-lib
            openssl
            udev
            libx11
            libxcursor
            libxrandr
            libxi
            libxcb
            sqlite
            dbus
          ];
          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [
            libxkbcommon
            wayland
            vulkan-loader
            fontconfig
            freetype
            alsa-lib
            udev
            libx11
            libxcursor
            libxrandr
            libxi
            sqlite
            dbus
          ]);
          RUST_BACKTRACE = "1";
          RUST_LOG = "info";
          CARGO_INCREMENTAL = "1";
        };

        ci = pkgs.mkShell {
          nativeBuildInputs = with pkgs; [
            rustc
            cargo
            clippy
            rustfmt
            pkg-config
          ];
          buildInputs = with pkgs; [
            libxkbcommon
            wayland
            vulkan-loader
            fontconfig
            freetype
            alsa-lib
            openssl
            udev
            libx11
            libxcursor
            libxrandr
            libxi
          ];
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixpkgs-fmt);

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.horizon-launcher}/bin/horizon-launcher";
        };
      });
    };
}
