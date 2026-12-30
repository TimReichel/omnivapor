# Omnivapor

Loads themes and plugins into the Steam client on Windows without hooking a DLL into Steam. Omnivapor runs as a program of its own and uses Steam's built-in debug interface (`-cef-enable-debugging`, only on 127.0.0.1:8080).

It reads themes with a `skin.json` and plugins with a JavaScript and Lua part, in the format that is common for Steam. The interface is in English, and in German on a German Windows.

Omnivapor is not affiliated with or supported by Valve. Steam is a trademark of Valve Corporation.

## Install
1. Download `omnivapor.exe` from the [latest release](../../releases/latest) and put it into a folder of its own.
2. Windows warns at the first start ("Windows protected your PC") because the program is not signed. Continue with "More info" and "Run anyway". To be sure, compare the checksum with `sha256` in `update.json` (`Get-FileHash omnivapor.exe`) or build Omnivapor yourself.

To remove it, switch off "Start automatically with Steam" under "Settings", quit Omnivapor next to the clock and delete the folders `%LOCALAPPDATA%\Programs\Omnivapor` and `%APPDATA%\Omnivapor`.

## Use
1. Start `omnivapor.exe`. Themes, plugins and options that another theme loader has set up in the Steam folder are taken over.
2. If that loader is still active, choose "Pause it and start Steam". This only renames `wsock32.dll` in the Steam folder, and "Back to the other theme loader" under "Settings" undoes it.
3. Switch on "Start automatically with Steam" under "Settings". From then on, just start Steam as usual.

If a theme renames an option in `skin.json`, `"formerly": { "name": "…", "values": { "old": "new" } }` in that option keeps the choices users have saved.

A click on a theme under "Themes" applies it, its options are below.

The "Catalog" page lists the themes and plugins from [omnivapor-themes](https://github.com/TimReichel/omnivapor-themes) and [omnivapor-plugins](https://github.com/TimReichel/omnivapor-plugins), as they are on the main branch there. One click installs or updates them. Updates replace the files that come with a theme or plugin, files you added yourself stay. "Uninstall", also for themes and plugins from elsewhere, moves a theme or plugin to the recycle bin; its saved settings and data are kept. An entry can set `"needs": "0.11"` in its `skin.json` or `plugin.json` if it requires a newer Omnivapor. A picture named `previews/<id>.jpg` at the top of the repository is shown with the entry, and under "Themes" once the theme is installed.

Your own themes belong in `%APPDATA%\Omnivapor\themes`, plugins in `%APPDATA%\Omnivapor\plugins`.

## Automatic start
Switching it on does three things, and switching it off undoes the last two:
- copies Omnivapor to `%LOCALAPPDATA%\Programs\Omnivapor`
- adds Omnivapor to the user's Windows autostart (`HKCU\...\Run`)
- puts the empty file `.cef-enable-remote-debugging` into the Steam folder, so that Steam opens its debug interface on every start

Omnivapor then waits for Steam next to the clock. If it is off, the theme ends as soon as the window is closed. Steam rebuilds its interface when that happens, games keep running.

## Structure
`background.rs` keeps the theme active, the window (`main.rs`, its colors and widgets in `look.rs`) is a separate process. The two talk through `config.json`, `status.json`, `open-panel` and `stop` in `%APPDATA%\Omnivapor`. Texts are in English in the code, their German translation is in `data/de.json`.

## Safety nets
- If a theme leaves a window empty, it is removed from that window after about 2.5 seconds.
- If Steam quits twice within 20 seconds after loading, Omnivapor switches the theme and plugins off.
- Sign-in and checkout are never changed.

## Protection against Steam updates
Some updates rename Steam's classes, and themes no longer fit. `heal.rs` remembers the style rules of the last version it has seen in `%APPDATA%\Omnivapor` (`steam-classes.txt`), compares them with the new ones after an update and derives the new names (`renamed.txt`). The result is shown in the log.
- Measured on the real renaming of November 2026: 8776 mappings match the table in `data/classmap.json`, 32 differ.
- Areas that Steam has rebuilt cannot be saved this way, the theme has to be adapted there.
- If the file for the debug interface goes missing, Omnivapor creates it again while autostart is on.

`data/baseline.txt` is the state that ships with the program, created with `omnivapor --steam-dir <Steam> --snapshot data/baseline.txt`. `data/extra.json` adds to the table in `data/classmap.json`.

## Recolored Steam rules
`@import "omnivapor:recolored";` in a theme's CSS inserts Steam's own color rules, already recolored for a dark, neutral theme: blue-grey surfaces lose their tint and get darker (`recolor.rs`). They are made on the user's PC, so the theme does not have to ship anything from Steam and stays right after Steam updates.
- In the client they come from the files in `steamui/css`. On store and community pages Omnivapor reads the stylesheets the page has loaded through the debug interface, without requests of its own.
- Steam's control blue becomes `--steam-blue-text`, `--steam-blue-surface`, `--steam-blue-light` and `--steam-blue-deep`. A theme that sets these variables gets an accent color, otherwise the blue stays.
- Online status, friends and the color schemes of the on-screen keyboard keep their colors.
- A later rule in the theme wins as usual, so put the import at the top.

## Theme scripts
They run when "Theme scripts" is on under "Settings". A script can control Steam, so only switch this on for themes you trust.

## Plugins
Omnivapor looks in `%APPDATA%\Omnivapor\plugins`, `Steam\millennium\plugins` and `Steam\plugins`. A plugin can control Steam and access files, so only switch on what you trust.
- Every Lua part runs in a process of its own. If it crashes, Omnivapor restarts it up to three times and Steam is not affected.
- Switching a plugin off rebuilds Steam's interface, games keep running.
- If a loaded plugin has a settings page, the window shows the button "Settings" next to it. The page opens in the Steam window (`panel.js`).
- Store and community pages: `webkit.js` and files from `add_browser_css`/`add_browser_js` run in an isolated area, as with a browser extension (`web.js`). The scripts of the page therefore cannot reach the Lua part.
- Plugins need internal functions that Steam does not export. Omnivapor reads them through the debug interface instead of rewriting Steam's files (`internals.js`, `expose_internals` in `engine.rs`).
- If a plugin finds nothing because of Steam's new notation for strings, its search is repeated with the old notation (`ready.js`). Fixes for individual plugins are in `data/plugin-fixes.json`.

Checked with Size on Disk 1.2.1 and Achievement Groups 2.1.1 against the files of Steam interface 11347972.

### Writing a plugin
A plugin is a folder with `plugin.json` (`name`, `common_name`, `version`, `description`, `useBackend`, `backendType: "lua"`), `dist/index.js` for Steam's interface, optionally `dist/webkit.js` for web pages, and `backend/main.lua` if it has a Lua part. In `index.js`, the variable `omnivapor` offers:
- `omnivapor.api`: the plugin SDK, for example `callable` for calls to the Lua part and `findModule` for Steam's own modules
- `omnivapor.register(exports, { title, content })`: reports the plugin as loaded; the second argument is the optional settings page
- `omnivapor.rerender()`: draws Steam's interface again

In Lua, `require("omnivapor")` returns the host functions (`steam_path`, `config`, `call_frontend_method` and others). See [omnivapor-plugins](https://github.com/TimReichel/omnivapor-plugins) for examples.

## Updates
Omnivapor asks GitHub once a day for a new version and offers it in the window. It is only installed after you click. Nothing is transmitted beyond what every web request contains (IP address, program name). "Check for updates" under "Settings" switches this off.
- All copies of the program are swapped. If the checksum is wrong, nothing changes. If the new version does not start, the old one comes back.
- Without internet: put `omnivapor.exe` and `update.json` (`version`, `sha256`, `notes`) into `Downloads\Omnivapor\update` or into the folder `update` next to the program. `test/package.sh` builds such a package.

To release a new version, raise the version in `Cargo.toml`, add a section with the same number at the top of `CHANGELOG.md` and bring it to `main`. GitHub then builds and releases it. The address for updates is `repository` in `Cargo.toml`.

## Limits
- Not supported: plugins with a Python part, plugins in the `.star` format.
- Not supported: direct access of plugins to the debug interface (`ChromeDevToolsProtocol`). Extendium, which loads Chrome extensions into Steam, needs it.
- On web pages, plugins see Steam's data (`g_…`) but cannot call functions of the page. Files from other servers that Steam forbids on its pages (fonts, for example) stay blocked.
- While Steam runs with its debug interface open, other programs on the same PC can control Steam through it.

## Build and test
    cargo test
    cargo build --release --target x86_64-pc-windows-gnu

After changing dependencies, run `python3 sdk/licenses.py`, which collects the license texts for the button "Licenses".

## License and origin
Omnivapor is released under the MIT license (see `LICENSE`). The licenses of all included packages are in `data/licenses.txt`.

`data/baseline.txt` contains only hash values and class names, no files from Steam.

`data/classmap.json` comes from [Millennium](https://github.com/SteamClientHomebrew/Millennium), Copyright (c) 2026 Project Millennium, MIT license (see `LICENSE-classmap.md`).

`data/sdk.js` is that project's plugin SDK `@steambrew/sdk` 1.1.2 (commit 97b5a33), LGPL-2.1 (see `LICENSE-SDK-LGPL.txt`), with two small changes described in `sdk/build.mjs`. The source comes with every release as `sdk-source.tar.gz`. To build it again, take the folder `src/typescript/sdk` from the project's repository, put `build.mjs` into it, run `npm install esbuild` and `node build.mjs`. A version of your own can be used without rebuilding Omnivapor as `%APPDATA%\Omnivapor\sdk.js`.
