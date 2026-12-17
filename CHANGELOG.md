# Changelog

All notable changes to this project are documented here. Format based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Project skeleton: Rust core with bindgen bindings, thin C shim, phpize build integration.
- Module loads on PHP 7.4 to 8.4 and shows its version in `phpinfo()`.
- `composer.json` for PIE, CI matrix, documentation, roadmap and ADRs.
