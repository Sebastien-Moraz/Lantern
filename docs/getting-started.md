# Getting started

[← Documentation](README.md)

- [Requirements](#requirements)
- [Install](#install)
- [First launch](#first-launch)
- [Connect to your server](#connect-to-your-server)
- [Several accounts and servers](#several-accounts-and-servers)
- [Interface language](#interface-language)
- [Updates](#updates)

## Requirements

| Platform | Requirements |
|---|---|
| Linux (x86_64) | A **Wayland** session and `libmpv` installed (`mpv-libs` on Fedora, `libmpv2` on Debian / Ubuntu) |
| Windows (x86_64) | Nothing else: `libmpv` is included |
| Android TV / Google TV | Android 8.0 or later, ARM (32 or 64 bit) |
| Server | A Jellyfin server. The optional [plugin](server-plugin.md) needs Jellyfin 12.4 or later |

The desktop app can also play [local files](desktop.md#local-files-and-urls) without any server.

## Install

Downloads are on [GitHub Releases](https://github.com/Sebastien-Moraz/Lantern/releases/latest), together with `SHA256SUMS.txt`. To check a download on Linux, put both files in the same folder and run:

```sh
sha256sum -c SHA256SUMS.txt --ignore-missing
```

### Linux: AppImage

```sh
chmod +x Lantern-<version>-x86_64.AppImage
./Lantern-<version>-x86_64.AppImage
```

The AppImage does **not** bundle `libmpv`: install it first. It needs the same major version of `libmpv` as the one it was built with, and a recent enough system C library.

### Linux: `.tar.gz`

```sh
tar -xzf Lantern-<version>-linux-x86_64.tar.gz
./lantern-<version>-linux-x86_64/lantern
```

At each start, Lantern adds its icon and menu entry under `~/.local/share`, so you can launch it from your application menu afterwards.

### Linux: Flatpak (build it yourself)

Releases do not ship a Flatpak. You can build one from a clone of the repository:

```sh
flatpak-builder --user --install --force-clean \
    --install-deps-from=flathub target/flatpak packaging/flatpak/app.lantern.Lantern.yml
```

The sandbox can only read your **Videos** and **Downloads** folders (read-only).

### Windows

| Package | How to use it |
|---|---|
| `Lantern-<version>-setup.exe` | Run it. It installs for the current user, without administrator rights. A desktop icon is optional |
| `Lantern-<version>-windows-x86_64.zip` | Extract the `Lantern` folder anywhere you can write to, then run `lantern.exe` |

See [Windows SmartScreen](troubleshooting.md#windows-smartscreen-warns-about-the-installer) if Windows warns you.

### Android TV / Google TV

Lantern is installed by sideloading `Lantern-tv.apk`.

**With `adb` from a computer:**

1. On the TV, open **Settings → System → About** and press **Android TV OS build** seven times to unlock developer options. (Menu names vary a little between devices.)
2. In **Developer options**, turn on USB debugging (network debugging).
3. From the computer:

   ```sh
   adb connect <TV address>
   adb install -r Lantern-tv.apk
   ```

4. Accept the debugging prompt on the TV if it appears.

**With a file manager on the TV:** copy the APK to the device, open it, and allow that app to install unknown apps when Android asks.

## First launch

The sign-in page opens in French. It looks for Jellyfin servers on your local network and offers:

- the servers it found (a single server is filled in for you),
- a **Server address** field, if yours is not listed,
- on desktop, **Play a local file without a server**.

To switch the desktop app to English before signing in: choose **Lire un fichier local sans serveur**, open **Préférences** in the sidebar, and set [the language](#interface-language).

## Connect to your server

1. Pick a server, or type its address, for example `<server address>:8096` or `https://jellyfin.example.com`.
2. Sign in with **Quick Connect** or with your user name and password.

If you leave out `http://` or `https://`, Lantern uses `http://`.

> [!IMPORTANT]
> Over plain HTTP your password and access token travel unencrypted. Use `https://` if the server is reachable from outside your home network.

### Quick Connect

1. Choose **Quick Connect**. Lantern shows a code.
2. On a device already signed in to the same server (web or mobile), open **Settings → Quick Connect** and enter the code.

This avoids typing a password with a TV remote. If Lantern says Quick Connect is disabled, the server administrator can enable it in the Jellyfin dashboard; otherwise use your password.

### Automatic discovery does not find my server

Discovery uses a UDP broadcast on port **7359**, which does not cross subnets, VPNs or many guest Wi-Fi networks. Type the address instead. See [Troubleshooting](troubleshooting.md#the-server-is-not-found).

## Several accounts and servers

You can stay signed in to several accounts, on the same server or on different ones.

| Action | Desktop | Android TV |
|---|---|---|
| Add an account | **Preferences → Server and accounts → Add an account** | Account entry of the side navigation → **Add an account** |
| Switch | **Preferences → Server and accounts → Use this account** | **Who's watching?** screen |
| Sign out | **Sign out** in Preferences | **Sign out** in Settings, then press again to confirm |

Adding an account keeps the current one signed in. On desktop, signing out also cancels that account's downloads in progress and clears the image cache.

## Interface language

French is the default; English is also available.

- **Desktop:** **Preferences → Interface → Interface language** (in French: *Préférences → Interface → Langue de l'interface*).
- **Android TV:** **Settings → Interface → Interface language** (in French: *Réglages → Interface → Langue de l'interface*).

The interface language is separate from the audio and subtitle language preferences.

## Updates

Lantern checks GitHub for a newer release when it asks you to, and on desktop also at startup.

- **Desktop:** **Preferences → About → Check for updates**, then **Install update** and **Restart**.
- **Android TV:** **Settings → About → Check for updates**, then **Install update**. Android asks you to allow Lantern to install unknown apps the first time, and to confirm the installation.

The download is checked against the release's SHA-256 checksum before anything is replaced; a file that does not match is refused.

On desktop, in-app installation works for the AppImage, the `.tar.gz` and the Windows builds, as long as Lantern can write where it is installed. Otherwise (a system package or a Flatpak, for instance), update the way you installed it.
