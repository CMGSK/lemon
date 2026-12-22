# Lemon

<p align="center">
<img src="assets/happy_lemon.jpg" alt="Motivational image" width="50">
</p>
<p align="center">
  <img src="assets/readme_motivational.jpg" alt="Motivational image" width="300">
</p>

## About

Lemon is a Linux desktop client for [Fluxer](https://fluxer.com), built with Rust and GPUI.

We plan to support all commonly used Fluxer features, including screen sharing with desktop audio and hardware acceleration on both NVIDIA and AMD GPUs on Linux.

For now, we’re focused on getting to an MVP. After that, we’ll slow down on new features and spend more time improving the architecture and performance.

## Out of scope

There are certain things we will not do: 

- Implement chat threads
- Implement rich presence functionality
- Integrate with third party accounts such as Steam, Twitter, Google...
- Support for Windows
- Explain why it is called lemon
- Fork VSCode
- Destroy the foundations of my friends' irrational thinking through critical thinking, philosophy and psychoanalysis

## Run from source

Install Rust 1.100 or newer, Clang and libclang 21 or newer, and `pkg-config`. Use your distribution's development packages for GLib, PipeWire, FFmpeg, and GStreamer 1.20 or newer (with its base, good, and libav plugins), plus the X11/Wayland, Vulkan, fontconfig, FreeType, PulseAudio, ALSA, libva, and libgbm libraries. Package names vary by distribution.

With `rustup`, run from the repository root:

```sh
rustup toolchain install stable
cargo run
```

### Release builds

Normal portable release build (generic x86-64, into `target/release/lemon`):

```sh
cargo build-release   # or: cargo build --release
cargo run-release     # or: cargo run --release
```

Host-tuned release build (`-C target-cpu=native`, into `target/native/release/lemon` so it keeps its own build cache):

```sh
cargo build-native
cargo run-native
```

On niri, Hyprland, Sway, and other Wayland desktops with `ext-image-copy-capture-v1`, Lemon shows its own share picker. Elsewhere, screen sharing uses `xdg-desktop-portal` and the portal backend for your desktop.

In the login window, enter your Fluxer instance URL and sign in.

> However, if you're far too gone to be hit by any natural light source, the Nix development shell 
> provides Rust and the native dependencies:

```sh
nix develop
```
