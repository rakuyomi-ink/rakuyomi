# rakuyomi

**Read manga on your Kindle. A redesigned rakuyomi for e-ink.**

rakuyomi is a manga reader plugin for [KOReader](https://github.com/koreader/koreader). This version gives it a new look and a home screen. Everything else works like the original.

<table>
  <tr>
    <td><img src="docs/src/images/redesign/home.png" width="260" alt="Home screen" /></td>
    <td><img src="docs/src/images/redesign/chapters.png" width="260" alt="Chapter list" /></td>
    <td><img src="docs/src/images/redesign/details.png" width="260" alt="Manga details" /></td>
  </tr>
</table>

### Credits

rakuyomi was made by [hanatsumi](https://github.com/hanatsumi), then kept going by Tachibana Shin, and is now maintained by [BaconDroid](https://github.com/BaconDroid). This version is built on BaconDroid's. The sources, downloads, reader and server are all their work.

With contributions from [enisbu](https://github.com/enisbu), [kravenos](https://github.com/kravenos), [AnthonyGress](https://github.com/AnthonyGress), [davidgith1](https://github.com/davidgith1), [leakspin](https://github.com/leakspin), [grvctr](https://github.com/grvctr), [Saizan](https://github.com/Saizan), [CalebPeterson404](https://github.com/CalebPeterson404), [cameronnold](https://github.com/cameronnold), [DVHcoding](https://github.com/DVHcoding), [cernoh](https://github.com/cernoh), [DermonCode](https://github.com/DermonCode), [FraI3mega](https://github.com/FraI3mega), [Funkey08](https://github.com/Funkey08), [Jofroop](https://github.com/Jofroop), [NOMADE55](https://github.com/NOMADE55), [mgrimace](https://github.com/mgrimace), [HernandezM-dev](https://github.com/HernandezM-dev), [ohaiibuzzle](https://github.com/ohaiibuzzle), [je09](https://github.com/je09), [rachelmgaldino](https://github.com/rachelmgaldino), [ramonhpr](https://github.com/ramonhpr), [T0pii](https://github.com/T0pii), [tramch](https://github.com/tramch), [yvolchkov](https://github.com/yvolchkov), [chiinthedesert](https://github.com/chiinthedesert), [issun-to-ookami](https://github.com/issun-to-ookami), [naestech](https://github.com/naestech), [trulow](https://github.com/trulow), and everyone who translated it. Thanks also to [KOReader](https://github.com/koreader/koreader), the [Aidoku community sources](https://github.com/Aidoku-Community/sources) and [kindlemodding.org](https://kindlemodding.org/). The redesign is by [Shriyashzzz](https://github.com/Shriyashzzz).

### What's new in this fork

- **A home screen** that opens first: continue reading, then Reading, Plan to read, Done and Categories tabs.
- **The same look on every screen:** chapter lists, search, details, notifications, settings, menus and popups.
- **Leave a chapter easily:** at the end of a chapter, a bar goes back to the chapter list or opens the next chapter.
- **Ratings and notes** for each manga, and **your own sleep screen** (your pictures, or the cover of what you're reading).
- **Fixes:** memory leaks that slowed long searches, a crash on chapters without numbers, cancelling downloads, and locked chapters.

### Install

New to Kindle modding? **Read the [step-by-step install guide](docs/manga-redesign.html)** ([view it as a page](https://shriyashzzz.github.io/rakuyomi/)). In short:

Already jailbroken with KOReader working? Skip to step 3.

1. **Jailbreak your Kindle** with the community guide at [kindlemodding.org](https://kindlemodding.org/), starting with its [jailbreak wizard](https://kindlemodding.org/jailbreak-wizard.html).
2. **Install KOReader** with [Getting KOReader](https://kindlemodding.org/jailbreaking/whats-next/getting-koreader/).
3. **Install this plugin:** download the zip for your device from this fork's [Releases](https://github.com/Shriyashzzz/rakuyomi/releases), unzip it, and copy the `rakuyomi.koplugin` folder into `koreader/plugins/` on the Kindle. Then restart KOReader.
4. **Install a source before searching:** in rakuyomi, tap **☰ → Manage sources → + ADD** and install one. Search finds nothing until you do.

Works on Kindle, Kobo, PocketBook, reMarkable and desktop Linux. **Android isn't supported** (see below).

Updates for this redesign come only from this fork's Releases. Installing an update from the original rakuyomi replaces it.

---

The rest of this README comes from the rakuyomi this version is built on.

> [!IMPORTANT]
>
> [BaconDroid's rakuyomi](https://github.com/BaconDroid/rakuyomi) is a maintained fork, the continuation of [@hanatsumi](https://github.com/hanatsumi)'s original project that Tachibana Shin took over when she stopped using e-readers. Credit for both belongs to them.
>
> The upstream repositories were deleted in 2026, so BaconDroid's fork hosts the original releases and user guide. This redesign has its own [releases](https://github.com/Shriyashzzz/rakuyomi/releases) and [install guide](https://shriyashzzz.github.io/rakuyomi/).
>
> `rakuyomi` currently supports all [Aidoku](https://github.com/Aidoku) sources including sources written with legacy SDK or next SDK ([Aidoku Community Sources](https://github.com/Aidoku-Community/sources)...)
>
> It also supports extensions from **LNReader**, **Mangayomi** (JavaScript and Dart), and **Tachiyomi/Mihon (Keiyoushi)**, and plugin image DRM.

## Supported platforms

Releases are built for Kindle, Kobo, PocketBook, reMarkable and desktop Linux.

### Android: not supported

Android needs the **Rakuyomi Bridge** companion app to load the Rust server through JNI, and that app went with the upstream account: nothing publishes `RakuyomiBridge.apk` anymore. The Android target is gone from CI for the same reason, so no `rakuyomi-android.zip` is released. Only the plugin zip was ever produced there, without the server it needs.

> [!TIP]
> If you want to run Rakuyomi as soon as you open Koreader, use this plugin: https://github.com/mgrimace/startrakuyomi.koplugin

## Earlier rakuyomi (before the redesign)

Features added by the earlier maintainers, all still in this version:
- Added last read time for manga, chapter
- Improved UI now you can see exactly which source manga belongs to
- Added cancel download methods to avoid freezing
- Fixed back button not working properly
- Added processing menu in chapter list
- Added "continue read"
- Correct write processing to save RAM to avoid freezing KoReader
- Added cleaner to free up memory
- Improved SQLite query method to speed up all operations by `200 times` including: library access, search, chapter list (`x300 times`)
- Details manga
- Aidoku source new SDK (0.7) support

<table>
  <tr>
    <td><img width="464" height="702" alt="image" src="https://github.com/user-attachments/assets/93edb17e-d690-40e5-843f-64dacc2d5deb" /></td>
    <td><img width="464" height="702" alt="image" src="https://github.com/user-attachments/assets/98436b56-f703-40b1-b662-69a13106c185" /></td>
    <td><img width="464" height="702" alt="image" src="https://github.com/user-attachments/assets/db0ad47b-6e19-4ce5-ba1a-f7a147777687" /></td>
  </tr>
  <tr>
    <td><img width="200" alt="image" src="https://github.com/user-attachments/assets/cccf4076-79d3-4eb2-af80-62266b0e7ede" /></td>
    <td><img src="https://github.com/user-attachments/assets/4edec936-8034-4467-bdce-5b060d799967" width="200" /></td>
    <td><img src="https://github.com/user-attachments/assets/1c5d29fe-5a2f-4bf9-8437-bd1afe1b4e8b" width="200" /></td>
  </tr>
<tr>
  <td><img src="https://github.com/user-attachments/assets/89397e28-65ae-46dc-b36f-dfc1d5e5b78c" width="200" /></td>
  <td><img src="https://github.com/user-attachments/assets/e71a161f-ffa0-4109-b602-3c36d3fddc2f" width="200" /></td>
  <td><img src="https://github.com/user-attachments/assets/36957374-89fb-490c-bea9-f52f750ca1d9" width="200" /></td>
</tr>
</table>
<em>Screens from before the redesign. Open source for Every One.</em>

<p align="center">
    <img src="docs/src/images/demo.gif" width="60%" />
    <br/>
    <em><small><a href="https://seotch.wordpress.com/ubunchu/">"Ubunchu!"</a> by Hiroshi Seo is licensed under <a href="https://creativecommons.org/licenses/by-nc/3.0/">CC BY-NC 3.0</a>.</small></em>
</p>

## Installation & Usage

Install from this version's [releases](https://github.com/Shriyashzzz/rakuyomi/releases), following the [install guide](https://shriyashzzz.github.io/rakuyomi/). Don't install builds from BaconDroid's releases on top: they replace the redesign.

For more on using rakuyomi, such as [offline mode](https://bacondroid.github.io/rakuyomi/user-guide/offline-mode.html) and the [recommended reader settings](https://bacondroid.github.io/rakuyomi/user-guide/reader-recommended-settings/README.html), see BaconDroid's [user guide](https://bacondroid.github.io/rakuyomi/).

## Cookie Sync Bot

Rakuyomi includes a Telegram bot for syncing Cloudflare cookies from your Android browser to your e-reader.

### Setup

1. Open Telegram and start the bot: [t.me/rakuyomi_bot](https://t.me/rakuyomi_bot) (or your self-hosted instance)
2. In KOReader, go to **Rakuyomi → Settings → Cookie Sync**
3. Tap **Pair Device** → enter the bot URL → send `/link CODE NAME` to the bot
4. Install [Get cookies.txt LOCALLY](https://chromewebstore.google.com/detail/get-cookiestxt-locally/cclelndahbckbenkjhflpdbgdldlbecc) in Kiwi Browser
5. When a source returns 403, export cookies via the extension and paste the JSON array into the bot chat

The Rust backend automatically syncs cookies on 403 and retries. If the retry also fails, the bot sends a notification so you know to refresh cookies.

### Self-hosting

See [telegram-cookie-bot/README.md](telegram-cookie-bot/README.md) for deployment instructions.

## Contributing

For information on how to contribute to rakuyomi, please check out the [Setting up the Environment](https://bacondroid.github.io/rakuyomi/contributing/setting-up-the-environment.html) section of BaconDroid's guide.

For changes to the Lua frontend only, `scripts/package-lua.sh [target]` packages them with the official server build, so you can try them without building the server.

