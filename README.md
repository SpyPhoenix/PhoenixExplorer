
<p align="center">
  <a href="https://github.com/SpyPhoenix/PhoenixExplorer">
  <img src="https://raw.githubusercontent.com/SpyPhoenix/PhoenixExplorer/refs/heads/main/github-repository/media/PhoenixExplorer.png" width="200" />
</p>

<p align="center">

  <img src="https://img.shields.io/github/license/SpyPhoenix/PhoenixExplorer" />
  <img src="https://img.shields.io/github/last-commit/SpyPhoenix/PhoenixExplorer" />

  <p align="center">

  <br/><br/>

### About

Phoenix Explorer is a file explorer written in Rust, and is built for Linux, developed & maintained by Spy Phoenix (Kynorie).

It's designed to be a fast, lightweight, and easy-to-use file explorer, and it contains a built in image-viewer and video/audio player.
There will never be ADs, paid features, etc. inside of Phoenix Explorer, and this project will remain FOSS (Free and Open Source Software) forever.

The file explorer comes with a built in Image viewer and an audio/video player built in Rust as well, however cannot be installed as seperate apps for now.

The project is licensed under the GPL Licesne.

---
### Installation

Phoenix Explorer is built from source for now. You need Rust 1.80 or newer (use [rustup](https://rustup.rs) if your distro's version is older), GStreamer for the video and audio player, and ffmpeg for video thumbnails.

**1. Install the dependencies**

Arch Linux:

```sh
sudo pacman -S --needed rust gstreamer gst-plugins-base gst-plugins-good gst-libav ffmpeg
```

Debian / Ubuntu:

```sh
sudo apt install cargo pkg-config libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  gstreamer1.0-plugins-good gstreamer1.0-libav ffmpeg libglib2.0-bin
```

Other distros: install Rust, the GStreamer development files with the base, good and libav plugins, and ffmpeg.

**2. Build and install**

```sh
git clone https://github.com/SpyPhoenix/PhoenixExplorer.git
cd PhoenixExplorer
./install.sh
```

(You can delete the github-repository folder if you want)
This builds the app and installs it for your user only, so it doesn't need `sudo`. It puts the binary in `~/.local/bin`, the icon in `~/.local/share/icons`, and adds Phoenix Explorer to your app menu.

Make sure `~/.local/bin` is in your `PATH`, then open Phoenix Explorer from your app menu or run:

```sh
phoenix-explorer
```

**Updating**

```sh
git pull
./install.sh
```

**Uninstalling**

```sh
rm ~/.local/bin/phoenix-explorer \
   ~/.local/share/applications/phoenix-explorer.desktop \
   ~/.local/share/icons/hicolor/512x512/apps/phoenix-explorer.png
```
