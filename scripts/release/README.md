# Release packages

Run **Release packages** from the GitHub Actions tab for a trial build. The
combined `release` artifact contains all seven packages and `SHA256SUMS`.
See [INSTALL.md](INSTALL.md) for installation and runtime requirements.

| Runner | Output |
| --- | --- |
| Ubuntu 24.04 x86-64 | Linux tar.gz, Arch pkg.tar.zst, Debian deb, Fedora rpm, Windows WSL ZIP |
| macOS on Apple silicon | arm64 DMG |
| macOS on Intel | x86_64 DMG |

For a release, keep the Rust workspace, desktop Cargo manifest and Tauri
config versions in sync, including both Cargo lockfiles. Run `just check`
and tag the checked commit with its version, for example `v0.1.0`. Pushing
a `vX.Y.Z` tag builds the same artifacts and creates a **draft** GitHub
release. Manual runs never create releases. Review the draft, check the
SHA-256 hashes, and test installs before publishing. Signing, notarization
and distro repository uploads are outside this workflow.

## Building locally

Use the pinned Rust toolchain, Node 22.12 or newer, pnpm and the
[desktop build prerequisites](../../clients/desktop/README.md). On macOS
install Xcode command line tools. On Linux install GNU tar, bsdtar, zip
and nFPM 2.49.2. To install nFPM with Go, run

```sh
go install github.com/goreleaser/nfpm/v2/cmd/nfpm@v2.49.2
export PATH="$(go env GOPATH)/bin:$PATH"
```

From the repository root run

```sh
pnpm install --frozen-lockfile
scripts/release/build.sh
```

Outputs for the current host go into `target/packages/`. Use the Ubuntu
24.04 runner for distributed Linux and WSL binaries. Building on a newer
host can introduce newer glibc requirements. The Windows ZIP uses WSLg and
installs the same .deb that the workflow tests on Ubuntu. It needs a manual
smoke test on Windows with WSL 2.
