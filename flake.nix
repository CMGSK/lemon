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
      # gpui-pre needs Rust >= 1.100, newer than nixpkgs' rustc.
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
        # str0m DTLS/SRTP crypto backend.
        openssl
        # Direct libopus voice encoding and decoding.
        libopus
      ]
      ++ gstPackages;
      # Plays videos and gifv embeds inline, and encodes/decodes voice Opus
      # and VA-API screen shares.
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
          # Generates test fixtures in src/media_player/tests.rs.
          pkgs.ffmpeg
          # A local server for the tests in src/voice/live_tests.rs.
          pkgs.livekit
          # Sets LIBCLANG_PATH for the pipewire crate's bindings.
          pkgs.rustPlatform.bindgenHook
        ];
        buildInputs = runtimeLibs ++ [
          pkgs.vulkan-headers
          pkgs.glib
          pkgs.pipewire
        ];
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
        GST_PLUGIN_SYSTEM_PATH_1_0 = pkgs.lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" gstPackages;
        # souphttpsrc needs GIO's TLS module for https.
        GIO_EXTRA_MODULES = "${pkgs.glib-networking}/lib/gio/modules";
      };
    };
}
