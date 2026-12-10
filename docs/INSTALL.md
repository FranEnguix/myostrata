# Installing Myostrata

Installers for each release are attached to its
[GitHub release](https://github.com/FranEnguix/myostrata/releases). Download only
from that page.

## Requirements

| System | Supported | Installer |
|---|---|---|
| Windows | Windows 10 (version 1809 or later) and Windows 11, x64 | `Myostrata_<version>_x64-setup.exe` (recommended) or `Myostrata_<version>_x64_en-US.msi` |
| macOS | macOS 11 Big Sur or later, Apple Silicon or Intel | `Myostrata_<version>_aarch64.dmg` (Apple Silicon) or `Myostrata_<version>_x64.dmg` (Intel) |
| Linux | x64 distributions with WebKitGTK 4.1, such as Ubuntu 22.04, Debian 12, Fedora 39 or later | `Myostrata_<version>_amd64.AppImage` or `Myostrata_<version>_amd64.deb` |

Every system also needs [Git](https://git-scm.com/downloads) 2.45 or newer. If
Git is missing or too old, Myostrata says so on start and does nothing else.

On Windows, Myostrata uses Microsoft Edge WebView2, which Windows 10 and 11
usually include. If it is missing, the setup program downloads it from
Microsoft.

## Check the download

Each release includes `SHA256SUMS.txt`. Compare the checksum of the file you
downloaded with the line for it:

- **Windows (PowerShell):** `Get-FileHash .\Myostrata_<version>_x64-setup.exe`
- **macOS:** `shasum -a 256 Myostrata_<version>_aarch64.dmg`
- **Linux:** `sha256sum -c SHA256SUMS.txt --ignore-missing`

## Signing

The installers are not signed with a commercial certificate yet. Your system
warns you before the first start, and the steps below accept the warning for
Myostrata only. Do not turn off SmartScreen or Gatekeeper.

Signing an installer is separate from the checksum above. The checksum shows
that the file is the one published on the release page.

## Windows

1. Run `Myostrata_<version>_x64-setup.exe`.
2. If Microsoft Defender SmartScreen shows "Windows protected your PC", choose
   **More info**, check that the app is `Myostrata_<version>_x64-setup.exe`,
   then choose **Run anyway**.
3. Follow the setup. Myostrata installs for the current user and needs no
   administrator rights.

The MSI installer is for managed deployments, and installs for all users.

To uninstall, use **Settings → Apps → Installed apps → Myostrata**.

## macOS

1. Open the `.dmg` that matches your Mac and drag **Myostrata** to
   **Applications**.
2. Open Myostrata. macOS says it cannot verify the developer, because the app
   is not notarized by Apple. Choose **Done**.
3. Open **System Settings → Privacy & Security**. Under Security, next to the
   message about Myostrata, choose **Open Anyway** and confirm.

macOS remembers the choice for this copy of Myostrata. To uninstall, move
**Myostrata** from Applications to the Trash.

## Linux

**DEB (Ubuntu, Debian and derivatives):**

```sh
sudo apt install ./Myostrata_<version>_amd64.deb
```

`apt` installs the libraries Myostrata needs. To uninstall, run
`sudo apt remove myostrata`.

**AppImage (other distributions):**

```sh
chmod +x Myostrata_<version>_amd64.AppImage
./Myostrata_<version>_amd64.AppImage
```

The AppImage needs FUSE 2 (`libfuse2` on Ubuntu, `fuse-libs` on Fedora) and
WebKitGTK 4.1 from your distribution.

## Updates

Myostrata does not download or install updates by itself. Choose **Check for
updates** in **Settings → About**, or turn on **Check for a new release when
Myostrata starts** in **Settings → Privacy & security** (off by default).
Myostrata then asks GitHub for the list of release tags, and sends no account
or project information. When a newer version exists, open **Releases** in
**Settings → About** and install it the same way as the first time.

## Build from source

See [README.md](../README.md#build-from-source) for the tools and commands.
`npm run tauri build` produces the installers for the system you build on.
