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
   them to a **draft** release, named the way PIE expects, e.g.
   `php_php_profiler-0.2.0_php8.3-x86_64-linux-glibc-nts.zip`.
7. Review the draft release assets and notes, then publish it.
8. Packagist picks up the tag automatically. Verify on a clean machine:
   ```bash
   docker run --rm -it php:8.3-cli bash
   # inside: install PIE (see https://github.com/php/pie/blob/main/docs/usage.md)
   pie install stratecode/php-profiler
   php --ri php_profiler
   ```

## Pre-releases

Tags such as `v0.2.0-alpha.1` are treated by Composer/PIE as unstable. Users
must opt in: `pie install stratecode/php-profiler:^0.2@alpha`.
