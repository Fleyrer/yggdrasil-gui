# Changelog

All notable changes, newest first. Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.1] - 2026-12-26

### Fixed

- Linux: the app closed right after starting on systems without `libGLESv2`.
- System VPN: connecting failed where SELinux is on (Fedora, Ultramarine). Nodes on the local network are not discovered there.
- System VPN: installing it clears files that a node run without NetworkManager left in `/run`, which SELinux kept the VPN from using.
- The background repeated when scrolling, with a lighter band across "Connected peers".
- A shadow of the closed panels showed at the bottom edge of small windows.

### Changed

- `build.sh` puts the finished packages in `dist/` and says which glibc a local AppImage needs.
- Screenshots moved to `docs/images/`, the plugin's tests to `tests/`.

## [0.1.0] - 2026-12-26

First release: Linux AppImage and Windows installer, with Yggdrasil 0.5.16.

[Unreleased]: https://github.com/Fleyrer/yggdrasil-gui/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/Fleyrer/yggdrasil-gui/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/Fleyrer/yggdrasil-gui/releases/tag/v0.1.0
