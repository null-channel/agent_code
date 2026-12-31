# Installing agentcode

Each package contains the desktop app and the `agentcode` CLI. The CLI also
runs the local server, which starts automatically when you open the app.
These initial packages are unsigned. Verify the download against SHA256SUMS.

## Windows x64

The Windows ZIP runs both the app and the server in your default WSL 2
distribution. It needs WSLg for Linux windows. Use Ubuntu 24.04 or newer.

1. If you already use WSL, check the default distribution (marked with a star)
   and WSL version with `wsl --list --verbose` in PowerShell. Run
   `wsl --update` if GUI support is missing. On a new machine, run
   `wsl --install -d Ubuntu-24.04` in administrator PowerShell, restart if
   prompted and open Ubuntu to finish creating your Linux user.
2. If needed, select Ubuntu with `wsl --set-default Ubuntu-24.04` (use the
   exact name from the list). This changes the default for all WSL commands.
3. Extract the entire ZIP to a local drive. Run `Install.cmd` and enter your
   Linux password when sudo asks. If apt cannot find dependencies, run
   `sudo apt update` in Ubuntu and try again.
4. Open agentcode from the Windows Start menu or run `Desktop.cmd`. In Ubuntu
   use `agentcode --version`. In PowerShell use `.\agentcode.cmd --version`
   from the extracted directory. The launchers use your current default distro.

Keep projects, Git and agent tools in Ubuntu. Paths in the app and CLI are
Linux paths. To uninstall, run `sudo apt remove agentcode` in that distribution
and delete the extracted folder.

## Linux x86-64

From the download directory, install the package for your distribution.
Use the actual filename in place of the pattern if several versions are present.

- Debian 13 or Ubuntu 24.04 and newer — `sudo apt install ./agentcode*.deb`
- Fedora — `sudo dnf install ./agentcode*.rpm`
- Arch — `sudo pacman -U ./agentcode*.pkg.tar.zst`

Open agentcode in your app launcher or run `agentcode-desktop`. To uninstall,
remove `agentcode` with the same package manager.

For a per-user installation, extract the tar.gz, keep the directory together
and run `bin/agentcode-desktop` or `bin/agentcode` inside it. Add that bin
directory to PATH if desired. You need glibc 2.39 or newer, GTK 3, WebKitGTK
4.1, Git and xdg-utils.

## macOS

Choose arm64 for Apple silicon or x86_64 for Intel. Open the DMG and drag
agentcode.app to Applications. This build has no Developer ID signature or
notarization. macOS may ask for approval in Privacy & Security. For the CLI
add `/Applications/agentcode.app/Contents/MacOS` to PATH, or link just
`/Applications/agentcode.app/Contents/MacOS/agentcode` into a directory on PATH.

## Optional agents

Install your agent programs where the server runs. For Claude, install the
Claude Code CLI and Node.js with npm. The SDK is a separate npm dependency.
Copy the folder containing `package.json` and `driver-claude` to a writable
directory. On Linux and WSL this folder is `/usr/lib/agentcode`, in the
tarball it is `lib/agentcode`, and on the DMG it is `agentcode-drivers`.
Inside the copy run
`npm install --omit=dev --omit=optional`. Set `AGENTCODE_CLAUDE_BRIDGE` to
the absolute path of the copy's `driver-claude/main.mjs` in your login environment, or set
`bridge` under `[drivers.claude]` in agentcode's config.toml. Restart the
server when idle and run `agentcode doctor` to check the setup.
