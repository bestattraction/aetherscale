---
name: linux-release-policy
description: Guidelines for selecting non-EOL Linux build runners and universal packaging targets when updating or building AetherScale Studio Linux releases.
---

# Linux Release & Non-EOL Runner Policy

Follow these rules whenever modifying `.github/workflows/release.yml` or building Linux distributions for **AetherScale Studio**:

## 1. Always Use an Active (Non-EOL) Linux LTS Runner
- Never pin a Linux build runner that has reached **End-of-Life (EOL)** or no longer receives standard security/LTS updates.
- **Compatibility vs. Support Rule:** Choose the **oldest still-supported (non-EOL) Ubuntu LTS** runner available on GitHub Actions so the compiled binary links against an older `glibc` and runs on the widest range of active Linux distros (Ubuntu, Debian, Linux Mint, Fedora, Arch, openSUSE):
  - `ubuntu-22.04` (Jammy Jellyfish LTS — standard support until **April 2027**, `glibc 2.35`).
  - Once `ubuntu-22.04` approaches EOL (or is removed by GitHub Actions), upgrade to `ubuntu-24.04` (Noble Numbat LTS — standard support until **April 2029**, `glibc 2.39`) and then the next active LTS.
- Before releasing, verify the runner version in `.github/workflows/release.yml` is still actively supported (check Ubuntu LTS schedule or `endoflife.date` if unsure).

## 2. Universal Packaging Across Major Distros (`x86_64`)
Keep all three Linux release artifacts enabled in `build-linux`:
1. **`AetherScale_Studio-x86_64.AppImage`** — Universal single-file executable for Fedora, Arch, openSUSE, Ubuntu, Debian, Mint, etc.
2. **`aetherscale-studio_<version>_amd64.deb`** — Native Debian/Ubuntu package with desktop entry & icon.
3. **`AetherScale_Studio-linux-x64.tar.gz`** — Portable archive with `libonnxruntime.so` and `bin/upscayl-bin`.

## 3. Runtime & Dependency Checks
- Ensure `bin/upscayl-bin` (Vulkan) and `libonnxruntime.so*` are bundled inside `dist_linux/` and `AppDir/usr/bin/`.
- Keep `AppRun` setting `LD_LIBRARY_PATH` so `AppImage` finds `libonnxruntime.so` cleanly on any distro.
