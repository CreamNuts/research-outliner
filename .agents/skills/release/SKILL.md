---
name: release
description: Prepare and verify a new versioned release of the research plugin and rgraph CLI (version sync, CHANGELOG, binary build, tests, public-hygiene check, and git tag). Use when the maintainer asks to cut or publish a release.
disable-model-invocation: true
---

# Release checklist for `research`

Follow this procedure when cutting a new semantic version `X.Y.Z` of the `research` plugin and `rgraph` CLI.

## 1. Sync version numbers

Update all three version manifests to `X.Y.Z`:
- `rgraph/Cargo.toml` (`package.version`)
- `plugin/.claude-plugin/plugin.json` (`version`)
- `plugin/.antigravity-plugin/plugin.json` (`version`)

## 2. Update `CHANGELOG.md`

Add a `## [X.Y.Z] - YYYY-MM-DD` section at the top of `CHANGELOG.md` using Keep a Changelog subsections (`Added`, `Changed`, `Fixed`, `Removed`).

Keep every note strictly public-safe:
- No private research project names, internal server names, local paths, or unreleased model codenames.
- Describe user-visible CLI, hook, and skill behavior directly.

## 3. Build cross-platform binaries & clean target

```sh
./scripts/build
rm -rf rgraph/target
```

Confirm `plugin/bin/darwin-arm64/rgraph`, `plugin/bin/linux-x86_64/rgraph`, and `plugin/bin/FINGERPRINT` are updated and `plugin/bin/rgraph --version` prints `rgraph X.Y.Z`.

## 4. Verify tests & public hygiene

```sh
(cd rgraph && cargo test --locked)
python3 -m unittest discover -s tests
TMPDIR=/tmp python3 -m unittest discover -s tests
rm -rf rgraph/target
```

Confirm no tracked files or compiled binaries leak local home paths (`/Users/<user>/`, `/home/<user>/`) or private environment details.

## 5. Commit, tag, and publish

Only after explicit maintainer confirmation:

```sh
git commit -m "chore(release): vX.Y.Z"
git tag -a "vX.Y.Z" -m "research vX.Y.Z"
git push origin main "vX.Y.Z"
```

Pushing the `vX.Y.Z` tag triggers `.github/workflows/release.yml`, which verifies versions, runs tests, attaches platform tarballs and `SHA256SUMS.txt`, and publishes the GitHub Release from `CHANGELOG.md`.
