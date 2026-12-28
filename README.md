# YouTube Ultra

A native Rust YouTube app for LG webOS TVs, with the look and features of
[YTKACE](https://github.com/itzzace/YTKACE) rethought for a television and its remote.

It is built on [YTNative](https://github.com/danzig666/ytnative): YTNative's YouTube client, sign-in
and hardware-decoded playback are underneath, and the whole interface on top is new. There is no
browser: the app draws its own UI with OpenGL ES and hands the video straight to the TV's decoder.

> Not affiliated with Google, YouTube, LG, YTKACE or YTNative. Use at your own risk.

## Screenshots

![Home: a floating glass tab bar over shelves of videos](docs/screenshots/home.jpg)

| | |
|---|---|
| ![The player: round glass controls, SponsorBlock segments on the seek bar](docs/screenshots/player.jpg) | ![A video's menu, held open over the page](docs/screenshots/menu.jpg) |
| ![The Library: history and playlists](docs/screenshots/library.jpg) | ![The Downloads tab](docs/screenshots/downloads.jpg) |
| ![Settings](docs/screenshots/settings.jpg) | |

All of them are from the simulator with its demo content (made-up videos), which runs the same UI
code as the TV build.

## What is new here

- **Edit screen**: arrange the home screen where it stands, with the arrows and OK or by dragging
  with the Magic Remote. The bar goes to any edge; tabs, rows, clock and buttons move or hide.
- **Layouts**: keep several arrangements (Everyday, Evening, Simple and your own) and switch by hand
  or at a set time (Settings > Appearance > Layouts). Each account has its own.
- **Five looks**: Glass, Ink, Daylight, Arcade and Aura (Settings > Appearance > Look).
- **Glass tab bar** instead of a sidebar. Hold OK on a tab to move, rename or hide it, or arrange
  them all in Settings > Home & tabs > Tabs. Pinned playlists and channels can be tabs too.
- **Player** with centre controls, a red seek bar and Up next below it. Choose which buttons it
  shows and in what order (Settings > Player > Player buttons).
- **Downloads**: a video, a Short, a whole playlist or the sound alone, up to 4K, with subtitles, on
  the TV or a USB drive. They go on after a restart, wait while a video streams (unless you say
  otherwise) and play without a connection.
- **SponsorBlock** with a colour of your own for each kind, and OK right after a skip to go back.
- **Play next** and **Play last** for the queue.
- **Motion**: videos open out of their card, pages slide, menus grow out of what you pressed. Still,
  calm, lively or bouncy, in Settings > Appearance.
- **Aura**: a slowly moving background in the colours of the focused video.
- **Settings** in twelve plain categories, with search; options that belong together open in place.
- **Updates** that install themselves after you leave the app.

## Install

Your TV needs webOS 4 or newer (details under [Requirements](#requirements)). Pick one way:

### With Homebrew Channel (recommended)

Works on rooted and unrooted TVs, and it is what lets YouTube Ultra update itself.

1. Install [Homebrew Channel](https://github.com/webosbrew/webos-homebrew-channel) on the TV. Its
   page explains how, with root or with LG's Developer Mode.
2. In Homebrew Channel, open **Settings > Add repository** and enter:

   ```
   https://raw.githubusercontent.com/dancikb/YouTube-Ultra/main/homebrew/apps.json
   ```

3. Go back to the list, choose **YouTube Ultra** and install it.

### From a computer, with LG's Developer Mode

1. On the TV, install the **Developer Mode** app from LG's store and follow
   [LG's steps](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app) to
   switch it on.
2. On the computer, install [LG's command line tools](https://webostv.developer.lge.com/develop/tools/cli-installation)
   and add the TV with `ares-setup-device`.
3. Download the `.ipk` file from the [latest release](https://github.com/dancikb/YouTube-Ultra/releases/latest).
4. Install it:

   ```bash
   ares-install --device <your TV> io.github.dancikb.ultra_<version>_arm.ipk
   ```

On a TV that is not rooted, LG removes Developer Mode apps when the session runs out, so extend it
in the Developer Mode app from time to time.

### Updates

YouTube Ultra looks for a new version about once a day. With Homebrew Channel on the TV it installs
the version after you leave the app, never while you watch. Afterwards a small popup under the tab
bar leads to what changed. **Settings > TV & app > Updates** has the switch (Update automatically; off,
the app asks first), a check by hand and the list of changes.

Without Homebrew Channel, install the new `.ipk` over the old one. Your settings and sign-in stay.

### Moving over from YouTube Ultra 1.1 or older

From 1.2.0 on, YouTube Ultra has a new ID (`io.github.dancikb.ultra`), because LG TVs switch off
their "Screen off" option for apps with "youtube" in the ID. To the TV it is another app, so 1.1 and
older cannot update to it by themselves. Once:

1. In the old app, back up your settings to a USB drive (**Settings > Account & about**).
2. Install the new version as described above. With Homebrew Channel the repository stays the same:
   choose **YouTube Ultra** in the list and install it. It appears beside the old one.
3. Open the new app, restore the settings from the USB drive and sign in.
4. Remove the old app. The new one does not see the videos it downloaded to the TV: download them again.

Updates after that install themselves as before.

### Coming from YTNative

YouTube Ultra installs beside YTNative. Back up the settings there, restore them here (Settings >
TV & app > Backup, on a USB drive), and sign in.

### Requirements

- An LG TV with webOS 4 or newer. YTNative, whose playback it uses, is tested on an LG C3 (OLED65C3, webOS 23 / 10.2.2),
  an LG BX (OLED55BX, webOS 5.5) and an LG C9 (OLED65C9, webOS 4.10.2; thanks to
  [2esq](https://github.com/2esq)). On webOS 4 video plays through the 4K engine only: no HDR yet, the
  picture stays full screen beside the comments, and speeds other than normal are not available.
  webOS 3 is not officially supported, but videos play on an LG HU80KS projector with webOS 3.7
  (from version 0.2.79; thanks to [chrisbrummel](https://github.com/chrisbrummel)), and a TV with
  webOS 3.9 (firmware 06.10.75) is reported to work too. Other webOS 3 devices are untested.
- **Some 2019 LG LCD TVs need a one-time fix before videos play.** On TVs with a Realtek chip of
  the k5lp or k3lp family, such as the **UM7100**, **UM7400** and **UM7600** (not the OLED models),
  the sandbox webOS runs apps in can lack a device the video player needs (`/dev/rtkmem`), and a
  video would close the app. YouTube Ultra checks for this and fixes it the first time a video is
  opened (from version 0.2.72):
  - On a rooted TV with Homebrew Channel, the fix works at once: open the video again.
  - Without root, YouTube Ultra installs LG's own sandbox settings for Developer Mode apps (downloaded
    from LG's developer site), which add the device. Then turn the TV off, unplug it for 15
    seconds and turn it on again. This is the fix Kodi's "webOS jailer fix" add-on uses; it has
    not been tried with YouTube Ultra yet, so please report how it went in
    [issue #8](https://github.com/danzig666/ytnative/issues/8).
- Any GPU: the app links only the generic `libGLESv2`, loads EGL at runtime and falls back where
  an extension or shader precision is missing (developed on Mali; other GPUs are untested).
- A Google account is optional: sign in with a code from **Settings > Accounts & child mode** to get
  your Home, Subscriptions, History, playlists and notifications. Without one, "Use without an
  account" stops the sign-in screen at start, channel groups (RSS) give a subscription feed, and
  Channels lists the groups' channels one by one.

## Features

**Browsing**
- Home, Subscriptions, Shorts, Channels, History, Library/playlists, My videos, Notifications,
  Music, Gaming, News, Podcasts, Live, Movies, Sports, Kids (YouTube Kids), pinned
  playlists/channels, channel groups and search (suggestions, filters, search history; typed on
  the TV's own keyboard or on YouTube Ultra's, Settings > TV & app > Search keyboard). Each can be a tab or stay under More.
- Mark as watched (a video, or a channel's loaded videos), Share as a QR code, original
  (untranslated) titles.
- BACK goes up to the tab bar; a double BACK exits.
- Notifications: the newest videos of the channels whose bell is set to All videos.
- Titles under thumbnails, configurable card size, OLED black background, accent colours,
  optional clock on the video lists.
- Video previews: a muted preview plays in the card the focus rests on (Settings > Home & tabs
  switches it off; not on webOS 4).
- Content filters: hide Shorts, watched videos, upcoming streams, mixes, per section; block
  channels.
- Multiple accounts and brand accounts, each with its own settings; settings PIN, child mode.

**Player**
- No ads. Up to 4K60, VP9 and AV1, **HDR10** (AV1), live streams.
- Two playback engines: the TV's own DASH player, and a direct hardware-decoder feed (the one
  used for 4K/VP9/AV1/HDR and live).
- The subscribe button of a subscribed channel sets its notification bell (All videos,
  Personalized, None) or unsubscribes, as on YouTube.
- Chapter selector (a list of the video's chapters, OK jumps there), chapters on the seek bar,
  storyboard previews while seeking, resume where you left off, keep up with live streams,
  autoplay / repeat, playback speed (per channel if you like).
- **Audio only**: sound alone over a black screen, no video downloaded.
- **Same volume for every video**: loud videos are turned down, as YouTube's own players do.
- **Ambient mode**: a soft glow in the video's colours in the black bars of 4:3 videos, Shorts
  and films.
- **Video details**: engine, codecs, resolution, bitrates, buffer and connection speed over the
  video.
- Subtitles with size, colour, font, bold, outline / shadow / box styles and auto-translate.
- Comments in a side panel (the video shrinks beside it) with replies, and **live chat** beside
  live streams, each message with the time it was sent. The Comments button shows the comment
  count, and is greyed out when a video has none.
- **Queue**: "Play next" and "Play last" in a video's menu; the queue shows above the suggestions in the
  player and under More.
- Sleep timer: a countdown set in the player's options that runs across the next videos, warns a
  minute before and pauses playback.
- CH+ / CH- and fast-forward / rewind can be set to video, seek, speed or chapter; optional seek
  confirmation with OK; the chapter's name when a new one starts; audio delay for lip-sync.
- OSD, comments and subtitles are dimmed automatically over HDR video.

**Settings**
- Playback modes (play next, repeat, list once / repeat / shuffle / reverse, pause or close after
  each video), remembered speed (per video, per channel, for all), OK button behaviour, auto-hide,
  seek step, number-key seeking, ending time, resume rules, preferred audio language.
- Subtitles per channel, thumbnail picture, content country, channels sorting.
- Content filters per section (Shorts, watched, upcoming, streams), blocked channels, watch and
  search history switches.
- **AI channels hidden** (on by default): channels on the community's
  [AiSList](https://github.com/Override92/AiSList) stay out of Home, the topics, search results,
  suggestions and autoplay; your subscriptions, playlists and history show everything. "Report as
  AI channel" in a video's menu shows a QR code that opens AiSList's form filled in, and hides the
  channel on this TV at once. The settings show how many videos were hidden so far.
- Accent and background colours (true black for OLED among them), and a hat on the logo at
  Halloween, Christmas and New Year (Settings > Appearance > Festive logos).

**Extras**
- **SponsorBlock** (per-category skip / ask / off, segment markers on the seek bar),
  **DeArrow** titles and thumbnails, **Return YouTube Dislike**.
- Cast from your phone: link with a TV code (Settings > Remote & phone), or, while the app is
  open, pick the TV from the YouTube app's cast menu (DIAL).
- Remote colour buttons can be mapped to actions; Magic Remote pointer, wheel and edge scrolling
  everywhere.
- **Recommendations on the TV's Home** (off by default): the newest videos of the Subscriptions
  feed as cards in LG Home's Recommended row, which opens them in the app — the row the stock
  streaming apps fill, also read by third-party homes.
- Interface in 46 languages (texts new in YouTube Ultra are in English for now), following the TV's language; YouTube is asked in
  the same language, so titles and dates come as youtube.com shows them there.
- Settings backup and restore (USB or app storage).
- **Filtered networks:** DNS over HTTPS and a proxy for the app's own traffic (Settings > TV &
  app > Network): `http://`, `socks5://` or `socks5h://host:port`, where `socks5h` lets the proxy look
  up the names too, which also gets around DNS filtering. When a network blocks the addresses of YouTube's image servers,
  thumbnails are fetched through another Google server instead. Video is fetched by the TV's
  player directly, without the proxy.
- **Problem report** (Settings > TV & app): the app's logs on screen, and a QR code to
  download them on a phone on the same Wi-Fi, with sign-in tokens and stream addresses removed.
  Attach the report when you open an issue.

## How it works

- **YouTube API:** a pure-Rust InnerTube client (`crates/yt-core`). It signs in with the TV device
  flow and uses the TV client for your personal feeds. Stream URLs come from a JS-less client
  profile; the signed-in TV client's (what private videos need) are solved with yt-dlp's ejs on
  QuickJS (`crates/yt-core/src/jsc.rs`).
  The client profiles live in [`config/clients.json`](config/clients.json), which the app refreshes at runtime,
  so a YouTube change can usually be fixed without a new release.
- **UI:** plx-native's GLES2 renderer, focus engine and widgets, driven by SDL2 on the TV.
- **Video:** either a generated DASH manifest played by LG's media service, or demuxed MP4/WebM
  access units fed to LG's `StarfishMediaAPIs` (hardware decode of H.264/VP9/AV1, HDR metadata
  from the bitstream).
- **Build:** cross-compiled from Windows or Linux for 32-bit ARM with `zig` as the linker. CI links against
  stub libraries generated from symbol lists, so no LG binary is ever needed or committed.

## Building

Requirements: Rust (see `rust-toolchain.toml`), `python -m pip install ziglang==0.13.0`.

```bash
rustup target add armv7-unknown-linux-gnueabi
cargo test -p yt-core          # library tests
cargo xtask build              # cross-build for the TV (+ DT_NEEDED check)
cargo xtask ipk                # package target/ipk/io.github.dancikb.ultra_<ver>_arm.ipk
cargo xtask install            # install on your TV over SSH (rooted TV; see docs/debugging.md)
```

A Windows simulator runs the same app in a 1920x1080 window (no video, everything else works):

```powershell
powershell -ExecutionPolicy Bypass -File tools/fetch-sim-deps.ps1   # once
cargo xtask sim
```

The simulator window opens with real YouTube data. Set `YTNATIVE_SIM_DEMO=1` first to fill it with
made-up videos instead; no network or account is needed then. It also runs on Linux.

The binary and crates keep the name `ytnative` inside, so changes from YTNative can still be merged.

## Documentation

- [docs/release.md](docs/release.md): how a release is made.
- [docs/debugging.md](docs/debugging.md): logs, crash symbolizing, TV tooling.
- [docs/feed-engine.md](docs/feed-engine.md): the hardware-decoder playback engine.
- [PLAN.md](PLAN.md): YTNative's original plan.

## Credits and license

- [YTNative](https://github.com/danzig666/ytnative) by danzig666 (GPL-3.0): the foundation, from the
  YouTube client to playback on the TV.
- [YTKACE](https://github.com/itzzace/YTKACE) by itzzace (MIT): the design and feature reference. Its
  code and icons are not used; everything was drawn and written for the TV.
- [SmartTube](https://github.com/yuliskov/smarttube) by Yurii Liskov: the app YTNative started from.
- [plx-native](https://github.com/GLinnik21/plx-native) by Gleb Linnik and contributors: the
  vendored UI core and much of the webOS integration (GPL-3.0).
- [SponsorBlock](https://sponsor.ajay.app), [DeArrow](https://dearrow.ajay.app) and
  [Return YouTube Dislike](https://returnyoutubedislike.com) for their public APIs.
- [AiSList](https://github.com/Override92/AiSList) by Override92 and contributors (CC BY-NC 4.0):
  the list of AI channels, downloaded by the app and not part of it.
- [QuickJS-ng](https://github.com/quickjs-ng/quickjs) (MIT, `vendor/quickjs`) running
  [yt-dlp's ejs](https://github.com/yt-dlp/ejs) challenge solver (Unlicense, with meriyah (ISC)
  and astring (MIT) bundled; `vendor/ejs`): the stream URLs of signed-in playback.
- Fonts: Inter (OFL) and other bundled fonts with their licences in `crates/app/pkg`; DejaVu and Roboto (Apache-2.0) for subtitles.

YouTube Ultra is licensed under the GNU GPL v3.0 (see [LICENSE](LICENSE)).
