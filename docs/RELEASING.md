# Releasing

Releases are distributed through [PIE](https://github.com/php/pie), the PHP
Foundation's installer that replaces PECL. PIE resolves packages from
[Packagist](https://packagist.org) and, when available, downloads prebuilt
binaries attached to the GitHub release; otherwise it builds from source.

## One-time setup

1. **Repository visibility.** packagist.org only indexes public repositories.
   The repository must be made public before the first published release
   (private distribution would require Private Packagist).
2. **Default branch.** Make sure `main` exists and is the default branch.
3. **Packagist account.** Sign in at <https://packagist.org> with GitHub
   (this also enables automatic updates through the GitHub integration).
4. **Submit the package.** Go to <https://packagist.org/packages/submit>, enter
   `https://github.com/stratecode/php-profiler` and confirm. Packagist reads
   `composer.json`; `"type": "php-ext"` marks it as a PIE extension.
5. **Auto-update.** On the package page, check that it shows as auto-updated.
   If not, add a GitHub webhook manually:
   - Payload URL: `https://packagist.org/api/github?username=<packagist-user>`
   - Content type: `application/json`, secret: your Packagist API token
     (Profile > Show API Token), event: just the push event.
6. **Actions permissions.** In GitHub, Settings > Actions > General >
   Workflow permissions: allow read and write (the release workflow uploads
   assets with `GITHUB_TOKEN`). If immutable releases are enabled, the
   workflow already creates *draft* releases, which is required.

## Release checklist

1. All roadmap items for the version are done and CI is green on `main`.
2. Update `version` in `Cargo.toml` (source of truth) and run `cargo build` to refresh `Cargo.lock`.
3. Move `Unreleased` entries in `CHANGELOG.md` under the new version.
4. If supported PHP versions changed, update `composer.json` `require.php`,
   `MIN_PHP` in `build.rs` and both workflow matrices together.
5. Commit (`chore(release): vX.Y.Z`), merge to `main`, then tag and push:
   ```bash
   git tag -a vX.Y.Z -m "vX.Y.Z"
   git push origin vX.Y.Z
   ```
6. The `Release binaries for PIE` workflow checks the tag matches
   `Cargo.toml`, builds one binary per PHP version / OS / arch and attaches
   them to a **draft** release, named the way PIE expects. The tag is used
   verbatim in the name, so a `v` tag gives e.g.
   `php_php_profiler-v0.2.0_php8.3-x86_64-linux-glibc-nts.zip` (PIE looks the
   release up by the same tag, so both sides agree).
   - glibc x86_64 and arm64 are built on Ubuntu 22.04 on purpose: binaries built
     on 24.04 need glibc 2.39 and do not load on Debian 12 (`php:*-bookworm`).
   - macOS arm64 is built on `macos-latest`.
   - musl (Alpine) x86_64 and arm64 are built by the `musl` job inside
     `rust:alpine` against the headers of `php:X.Y-cli-alpine`, smoke-tested in that
     image and attached to the same draft release.
7. Easiest way, no local clone: Actions tab > "Release binaries for PIE" > Run workflow,
   branch `main`. The tag is derived from `Cargo.toml` (`v` + version), the run fails if it
   already exists, and the tag is created at that commit when the release is published.
   Pushing the tag yourself (step 5) works too.
   Do not create the release by hand. The workflow creates a draft, attaches 30 assets
   (6 PHP versions x glibc x86_64, glibc arm64, macOS arm64, musl x86_64, musl arm64)
   and publishes it by itself when all of them are present. If any build fails the
   release stays a draft: fix the cause and re-run the failed jobs. Immutable
   releases are enforced, so a release published without its assets is lost for good
   (that is why `v0.1.0` was skipped).
8. Packagist picks up the tag automatically. Verify on a clean machine:
   ```bash
   docker run --rm -it php:8.3-cli-bookworm bash      # also try php:8.3-cli-alpine
   # inside: install PIE (see the PIE docs), then:
   pie install stratecode/php-profiler
   php --ri php_profiler
   ```
   If PIE does not find a binary it falls back to compiling from source, which
   needs `cargo` and libclang; that is the symptom of a misnamed or missing asset.

## Pre-releases

Tags such as `v0.2.0-alpha.1` are treated by Composer/PIE as unstable. Users
must opt in: `pie install stratecode/php-profiler:^0.2@alpha`.
