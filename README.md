<p align="center">
  <img src="assets/brand/hookecho-logo.png" alt="HookEcho" width="300">
</p>

# HookEcho

**Live weather radar without the clutter.**

HookEcho helps you see where rain and storms are, where they are moving, and whether a warning
affects you. Open it in a browser or install the app on Windows, Linux, Android, or Mac.

No account. No ads. No API key. Free and open source.

[Open live radar](https://app.hookecho.io/) ·
[Download the app](https://github.com/d4vid87/hookecho/releases/tag/latest) ·
[Visit the website](https://hookecho.io/) ·
[Get help](https://github.com/d4vid87/hookecho/issues)

![HookEcho replaying the Moore, Oklahoma tornado of May 20, 2013](docs/shots/hero.gif)

## On Android

<img src="site/public/shots/hookecho-android.gif" alt="HookEcho radar and layers recorded on an Android phone" width="320">

Recorded on a Samsung Galaxy S24 Ultra. [Watch both phone demos](https://hookecho.io/#android).

## Current interface

| Reflectivity | Velocity |
| --- | --- |
| ![Archived supercell reflectivity](docs/shots/reflectivity.jpg) | ![Archived storm velocity](docs/shots/velocity.jpg) |

| Layers and observations | Storm attributes |
| --- | --- |
| ![Floating layers and labeled map controls](docs/shots/layers.jpg) | ![Storm list with selected cell attributes](docs/shots/stormtable.jpg) |

![Selected storm cell with all attributes visible](docs/shots/cellconsole.jpg)

[See the complete screenshot gallery](docs/technical-reference.md#screenshots).

## Start here

The quickest way to use HookEcho is to [open the radar in your browser](https://app.hookecho.io/).
There is nothing to install.

On your first visit:

1. Let HookEcho use your location to choose the closest radar, or search for a place.
2. The newest radar picture opens automatically.
3. Press **Play** to watch the rain and storms move.
4. Press **LIVE** at any time to return to the newest picture.

You can install the website on a phone, tablet, or Chromebook from your browser's **Add to Home
Screen** or **Install app** option.

## Install the app

The installed app is useful when you want a dedicated window, stronger alerts, saved workspaces,
or deeper weather tools.

Open the [latest build](https://github.com/d4vid87/hookecho/releases/tag/latest), then choose the
file for your device.

| Your device | File to choose | What to do |
|---|---|---|
| Windows 10 or 11 | `HookEcho-setup-x86_64.exe` | Open the file and follow the installer. |
| Ubuntu or Debian Linux | `HookEcho-amd64.deb` | Double-click the file, or use the short command below. |
| Other 64-bit Linux computers | `HookEcho-x86_64.AppImage` | Make the file runnable, then open it. |
| Android 10 or newer (64-bit) | `HookEcho-arm64-v8a.apk` | Open the file and allow installation from your browser or Files app when asked. |
| Mac | `HookEcho-macos.zip` | Unzip it and open HookEcho. The Mac version is still experimental. |

For Ubuntu or Debian:

```sh
sudo apt install ./HookEcho-amd64.deb
```

For the AppImage:

```sh
chmod +x HookEcho-x86_64.AppImage
./HookEcho-x86_64.AppImage
```

The Windows and Mac files are not signed by a publisher, so both systems warn before opening them.
First make sure the file came from the release page above. GitHub lists a SHA-256 beside each file
there; `sha256sum FILE`, or `Get-FileHash FILE` on Windows, should give the same one. Then, on
Windows, choose **More info → Run anyway**. On Mac, open **System Settings → Privacy & Security →
Open Anyway**. If the hash is different, delete the file.

HookEcho is currently in beta, and it is not in any app store yet: no Play Store, F-Droid, Flathub,
Snap, winget or Homebrew listing is ours. Please
[report anything that does not work](https://github.com/d4vid87/hookecho/issues/new).

### WSV3 test builds

The `feat/wsv3-redesign` branch of the `iyarugt-888/hookecho` fork publishes its own builds, with
the redesigned desktop workspace and the watch app. They are separate from the builds above:

| | Builds above | WSV3 test builds |
|---|---|---|
| Where | [`d4vid87/hookecho`, `latest`](https://github.com/d4vid87/hookecho/releases/tag/latest) | [`iyarugt-888/hookecho`, `wsv3-latest`](https://github.com/iyarugt-888/hookecho/releases/tag/wsv3-latest) |
| Windows | `HookEcho-setup-x86_64.exe` | `HookEcho-setup-x86_64.exe` or `HookEcho-portable-x86_64.exe` |
| Android phone | `HookEcho-arm64-v8a.apk` | `HookEcho-wsv3-arm64-v8a.apk` |
| Wear OS watch | none | `HookEcho-wsv3-wearos.apk` |
| Linux, Mac | yes | none: [build it](CONTRIBUTING.md#set-up) |
| Updates | download the new file yourself | the app offers each new build |

- **Which build is it?** The release title has the build number, and its `build.json` has the
  commit and each file's SHA-256. The app shows its build number in **Preferences → Help** after
  **Check now**. Both channels can carry the same version number, so go by the build number.
- **They replace each other.** Both use the same app identity (`io.hookecho.HookEcho` on Android,
  one Windows installer id), so a device holds one or the other.
- **"App not installed" on Android** means the HookEcho already there was signed with another key.
  Uninstall it, then install the test build. **Uninstalling erases your places and settings**, and a
  settings backup saved on the phone goes with them, so set up
  [settings sync](docs/sync.md) first if you want to keep them. It needs a one-time setup with a
  Google account of your own.
- The fork also has a release called `latest`, from September 2026. Do not use it: its Android file
  is unsigned, which no phone installs.

## What you can do

- Watch live rain and storms move across the map.
- See official weather warnings and open the full message.
- View lightning, rainfall, wind, clouds, smoke, and other useful layers.
- Tap anywhere for the local forecast.
- Save important places and receive nearby warning alerts.
- Look ahead with model forecasts, including forecast radar.
- Replay major storms and past radar scans.
- Change the map style, colors, units, and alert sounds.
- Compare several radar views when you want more detail.

Everyday controls stay simple. The deeper weather tools remain available without crowding the
main map.

## Find your way around

- **Search box:** find a place, radar, setting, or weather layer.
- **Play button:** animate recent radar pictures.
- **Timeline:** move backward through recent scans or forward into forecast radar.
- **LIVE button:** jump back to current conditions.
- **Layers button:** turn warnings, lightning, forecasts, and other information on or off.
- **Map button:** choose a different background map.
- **Alert bell:** see warnings covering the area on screen.

![HookEcho showing the layer panel over a historic storm](docs/shots/layers.jpg)

## Made for different kinds of weather watchers

**For everyday use:** open the map, see whether rain is coming, and read warnings without learning
radar terms.

**For outdoor plans:** save home, work, events, or travel stops and watch the weather near each
place.

**For weather enthusiasts:** compare radar products, split the screen, inspect storm structure,
use forecast layers, and replay historic events. These tools stay tucked away until you ask for
them.

## Alerts

HookEcho can warn you when official weather alerts approach a saved place. Depending on your
device, alerts can appear in the app, browser, phone notification, email, Discord, Telegram, or
another service you connect.

The app explains what the warning is, where it is, and when it expires. Emergency warnings are
shown and sounded more strongly than routine notices.

## Privacy

HookEcho has no user accounts, ads, or app tracking. Radar, forecasts, and warnings come from
public weather services. Your settings are kept on your device unless you connect a syncing or alert
service. Some requests have to say where: a saved place, or your position if you allow it, is sent to
the weather service that answers for it, and the browser version passes most requests through a relay
on our site. [What is sent, to whom, and how to stop it](https://hookecho.io/privacy/).

## Need help?

- **The map chose the wrong area:** search for your town, postcode, or nearest radar.
- **Radar looks old:** press **LIVE** and check the time shown at the bottom.
- **A layer is missing:** open **Layers** and turn it on.
- **Location was blocked:** search manually; location access is optional.
- **The installed app will not open:** try the browser version first, then report your device and operating system.

Questions are welcome in [GitHub Issues](https://github.com/d4vid87/hookecho/issues) or on
[Discord](https://discord.gg/VNMW2Gyg4V).

## For technical users

The [technical reference](docs/technical-reference.md) covers advanced radar products, data
sources, workspaces, remote control, Home Assistant, MQTT, plugins, command-line options,
development, and testing.

- [User guide](docs/GUIDE.md)
- [Weather-data guide](docs/DATA.md)
- [Plugin guide](docs/plugins.md)
- [Sync guide](docs/sync.md)
- [Contributing](CONTRIBUTING.md)
- [Project roadmap](ROADMAP.md)

## License

HookEcho is free and open source under the [MIT License](LICENSE).
