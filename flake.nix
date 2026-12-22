{
  description = "lemon: a GPUI desktop client for Fluxer";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, rust-overlay, ... }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ (import rust-overlay) ];
      };
      rust = pkgs.rust-bin.stable.latest.default.override {
        extensions = [
          "rust-src"
          "clippy"
          "rustfmt"
        ];
      };
      runtimeLibs = with pkgs; [
        wayland
        vulkan-loader
        libxcb
        libxkbcommon
        libx11
        fontconfig
        freetype
        openssl
        libopus
        libgbm
      ]
      ++ gstPackages;
      gstPackages = with pkgs.gst_all_1; [
        gstreamer
        gst-plugins-base
        gst-plugins-good
        gst-plugins-bad
        gst-libav
      ];
    in
    {
      devShells.${system}.default = pkgs.mkShell {
        nativeBuildInputs = [
          rust
          pkgs.pkg-config
          pkgs.ffmpeg
          pkgs.livekit
          pkgs.samply
          pkgs.rustPlatform.bindgenHook
        ];
        buildInputs = runtimeLibs ++ [
          pkgs.vulkan-headers
          pkgs.glib
          pkgs.pipewire
        ];
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
        GST_PLUGIN_SYSTEM_PATH_1_0 = pkgs.lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" gstPackages;
        GIO_EXTRA_MODULES = "${pkgs.glib-networking}/lib/gio/modules";
      };
    };
}
