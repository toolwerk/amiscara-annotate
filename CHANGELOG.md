# Changelog

Alle nennenswerten Änderungen an Amiscara Annotate stehen hier.

Das Format folgt [Keep a Changelog](https://keepachangelog.com/de/1.1.0/), die Versionierung [Semantic Versioning](https://semver.org/lang/de/).

## [Unreleased]

### Added

- Cargo-Workspace (Edition 2024) mit den Crates `annotate-model`, `annotate-engine`, `annotate-core` und `annotate-ffi`, Workspace-Lints, Lizenzprüfung mit `cargo deny` sowie `scripts/check.sh`, `scripts/test-linux.sh` und `setup.sh` (#1)
- PDFium-Binärdateien aus `bblanchon/pdfium-binaries` mit festgehaltener Version und Prüfsummen (`vendor/pdfium.lock`), `scripts/fetch-pdfium.sh` für Laden, Prüfen und ein XCFramework mit Slices für macOS (arm64 und x86_64), iOS-Gerät und iOS-Simulator, Lizenztexte in `third_party/pdfium/` (#2)
