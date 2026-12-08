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
        # webrtc dlopens these for audio playout.
        libpulseaudio
        alsa-lib
        # The VA-API decoder dlopens libavcodec and libavutil.
        ffmpeg
        # The VA-API encoder dlopens libva directly; without it, screen shares
        # fall back to the software OpenH264 encoder.
        libva
      ]
      ++ gstPackages;
      # Plays videos and gifv embeds inline: souphttpsrc, isomp4 and pulsesink
      # are in good, the decoders in libav.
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
          # webrtc-sys links a prebuilt libwebrtc that needs clang >= 21.
          pkgs.llvmPackages_21.clang
          # The ffmpeg CLI generates streams for the VA-API decoder check.
          pkgs.ffmpeg
          # A local server for the tests in src/voice/live_tests.rs.
          pkgs.livekit
          # Sets LIBCLANG_PATH for the pipewire crate's bindings.
          pkgs.rustPlatform.bindgenHook
        ];
        CC = "clang";
        CXX = "clang++";
        buildInputs = runtimeLibs ++ [
          pkgs.vulkan-headers
          pkgs.glib
          # Headers for webrtc-sys' VA-API decoder. It dlopens libavcodec and
          # libavutil at runtime instead of linking them.
          pkgs.ffmpeg.dev
          pkgs.pipewire
        ];
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
        GST_PLUGIN_SYSTEM_PATH_1_0 = pkgs.lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" gstPackages;
        # souphttpsrc needs GIO's TLS module for https.
        GIO_EXTRA_MODULES = "${pkgs.glib-networking}/lib/gio/modules";
      };
    };
}
