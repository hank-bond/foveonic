{
  description = "Foveonic, a photo editor for Sigma X3F files";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      lib = pkgs.lib;
      id = "app.foveonic.Foveonic";
      # winit and wgpu load these at run time rather than linking them.
      graphicsLibraries = with pkgs; [
        vulkan-loader
        wayland
        libxkbcommon
        libx11
        libxcursor
        libxi
        libxrandr
      ];
      foveonic = pkgs.rustPlatform.buildRustPackage {
        pname = "foveonic";
        version = (lib.importTOML ./Cargo.toml).workspace.package.version;
        src = self;
        cargoLock.lockFile = ./Cargo.lock;
        cargoBuildFlags = [ "-p" "foveonic-gui" ];
        nativeBuildInputs = with pkgs; [
          cmake
          rustPlatform.bindgenHook
          imagemagick
        ];
        # CMake builds libjxl inside Cargo; the package itself is not a CMake project.
        dontUseCmakeConfigure = true;
        # The workspace tests need a GPU and photographs; CI runs them.
        doCheck = false;
        FOVEONIC_BUILD_REVISION = self.rev or self.dirtyRev or "unknown";
        postInstall = ''
          desktop=crates/foveonic-gui/assets/linux
          install -Dm644 $desktop/${id}.desktop -t $out/share/applications
          install -Dm644 $desktop/${id}.metainfo.xml -t $out/share/metainfo
          mkdir -p $out/share/icons/hicolor/512x512/apps
          magick crates/foveonic-gui/assets/icon.png -resize 512x512 \
            $out/share/icons/hicolor/512x512/apps/${id}.png
          install -Dm644 LICENSE -t $out/share/licenses/${id}
        '';
        # Runs after fixup shrinks the run path, which would otherwise drop
        # libraries that are only loaded at run time.
        postFixup = ''
          patchelf --add-rpath ${lib.makeLibraryPath graphicsLibraries} $out/bin/foveonic-gui
        '';
        meta = {
          description = "Photo editor for Sigma X3F files";
          homepage = "https://foveonic.app";
          license = lib.licenses.agpl3Only;
          mainProgram = "foveonic-gui";
          platforms = [ system ];
        };
      };
    in
    {
      packages.${system}.default = foveonic;

      devShells.${system}.default = pkgs.mkShell {
        inputsFrom = [ foveonic ];
        packages = with pkgs; [ clippy rustfmt python3 exiftool vulkan-tools ];
        # The pip-installed Pillow used by test scripts links zlib.
        LD_LIBRARY_PATH = lib.makeLibraryPath (graphicsLibraries ++ [ pkgs.zlib ]);
      };
    };
}
