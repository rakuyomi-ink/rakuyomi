# Contributing

Thanks for helping! Bug reports, ideas and code are all welcome.

## Reporting a problem

Open an [issue](https://github.com/rakuyomi-ink/rakuyomi/issues/new/choose) and pick the form that fits:

- **Bug report:** something in rakuyomi misbehaves.
- **Extension bug report:** one source returns wrong results, empty lists or a 403.
- **Feature request:** something you'd like it to do.

Questions and early ideas go in [Discussions](https://github.com/rakuyomi-ink/rakuyomi/discussions).

## How the code is laid out

- `frontend/rakuyomi.koplugin/`: the KOReader plugin, in Lua. All the screens live here.
  - `widgets/MangaStyle.lua`: the shared look (text, buttons, tags, title bar, page bar). Change a style here, not in each screen.
  - `widgets/MangaList.lua`: the list screen most pages are built on.
  - `MangaHome.lua`: the home screen.
- `backend/`: the server, in Rust. It finds manga, talks to sources and stores your library.
- `docs/manga-redesign.html`: the install guide, published at [rakuyomi-ink.github.io/rakuyomi](https://rakuyomi-ink.github.io/rakuyomi/).

## Trying a change

Most changes only touch the Lua frontend. You don't need to build the server for those:

```sh
scripts/package-lua.sh            # for a Kindle on firmware 5.16.3 or newer
scripts/package-lua.sh kindle     # other targets: kindle, kindlea9, aarch64, desktop
```

It downloads the official server build, swaps in your Lua files, and gives you:

- `build/package/<target>/rakuyomi.koplugin`: copy this folder to `koreader/plugins/` on your device, then restart KOReader.
- `build/rakuyomi-<target>-<commit>.zip`: the same, zipped to share.

For changes under `backend/`, set up the full environment with [BaconDroid's guide](https://bacondroid.github.io/rakuyomi/contributing/setting-up-the-environment.html) and build with `scripts/build-all.sh`.

## Before you open a pull request

- **Lint:** `luacheck frontend/` must pass. Install it with `luarocks install luacheck`. CI runs the same check on every pull request.
- **Tests:** `devenv shell test-frontend` runs the Lua tests (`*_spec.lua`).
- **Try it on a device.** E-ink behaves differently from a computer screen: check the screens you touched, and include screenshots.
- **Commit messages** follow [Conventional Commits](https://www.conventionalcommits.org/), for example `fix(reader): keep the chapter bar above the footer`. Keep the subject short, and explain the why in the body.
- **One change per pull request,** so it's easy to review.

## Releases

Releases are built by the **Release** workflow from the official server build plus this repo's Lua. To make one, push a tag named after the server version it builds on, with a suffix:

```sh
git tag v1.45.6-manga.2
git push origin v1.45.6-manga.2
```

The workflow builds the zips for every device and publishes them as a release. Edit the release notes on GitHub afterwards.

## Credits

rakuyomi was made by hanatsumi, kept going by Tachibana Shin, and is maintained by BaconDroid. See the [README](README.md#credits) for everyone who contributed.
