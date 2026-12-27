# Desktop Bar

A floating taskbar for Windows 11, written in Rust. Each monitor gets a centered bar without a drop shadow. Pin apps, switch windows and open quick settings. Select the middle pill for music, timers, to-dos and your calendar.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/bar-light.png">
  <img src="docs/bar-dark.png" alt="Centered Desktop Bar with system readings, clock, Home and pinned apps" width="100%">
</picture>

## Try it first

From the folder containing `desktop-bar.exe`, run this command in PowerShell.

```powershell
.\desktop-bar.exe --try
```

Trial mode leaves the Windows taskbar and keyboard shortcuts in place. Quit the trial before starting a normal session. Close any other taskbar replacement first.

| Command | Effect |
| --- | --- |
| `.\desktop-bar.exe` | Start the bar or open settings if it is already running. By default, a normal session replaces the Windows taskbar, Start and Alt+Tab. |
| `.\desktop-bar.exe --quit` | Exit and return control to Windows. |
| `.\desktop-bar.exe --restore` | Restore the Windows taskbar from its recovery file after an interrupted exit. |
| `.\desktop-bar.exe --install` | Install for the current user, create a Start shortcut and launch the installed copy. |
| `.\desktop-bar.exe --uninstall` | Remove the installed copy. A separate prompt asks whether to delete local data. |

Click an app to bring it forward. Clicking its icon again cycles its windows, or minimizes it if it has only one. Hover to pick a specific window. Tap **Alt+Tab** to switch immediately or hold Alt to see the picker. Under **Settings → Bar**, choose the screen edge, which apps to show on each screen and when the bar hides.

### Profiles and window previews

Windows that share a launcher can have separate bar buttons. Desktop Bar uses the app ID, shortcut and window icon that Windows supplies. Chrome profiles can stay separate even when they share a process. Windows with the same identity and artwork normally share a button. Floating browser previews get their own group. When multiple groups share a process, use **Close** or **Close all windows** to close only the chosen group.

Alt+Tab follows recent foreground use. A window stays available even if it floats above other apps. The switcher remembers only open windows and keeps that order in memory. Windows can withhold a live preview, in which case the card may display an icon or a blank image.

**Quick settings → Screenshot** opens the Windows snipping overlay. Win+Shift+S and Print Screen keep their Windows behavior. The bar holds its position while you select a region and while Windows restores focus. When Desktop Bar is at the top, it asks Windows to move a separately movable toolbar to the bottom. If Windows combines the toolbar with the capture surface, the controls stay at the top. A bottom bar leaves Windows placement unchanged.

## Music

Music controls and the live spectrum are on by default for new configurations. The bar reads playback information from Windows. While the spectrum is visible and music is playing, WASAPI loopback analyzes the selected output device's mix in memory. Other sounds playing on that device can move the seven bars too. The analyzer never opens a microphone, saves audio or sends it anywhere.

Under **Settings → Home panel**, turn off **Music spectrum** to keep playback controls without the analyzer. Turn off **Music** to disable both. Existing music preferences carry over.

## Privacy

Desktop Bar has no analytics, automatic update checks or required account. It uses live Windows information for apps, windows, tray icons, system load and microphone or camera activity indicators. Enter a display name under **Settings → General** if you want a personal greeting.

### Optional features

These features start **off**. Open **Settings → Privacy** for the main switches and links to related settings.

| Setting | What it accesses |
| --- | --- |
| Remember what I copy | Saves newly copied text, file paths and images, including screenshots, in a searchable local history. Enables Stash in Home and makes Win+V available. You can turn off Win+V under **Shortcuts**. |
| Notifications → Screenshots | With clipboard history enabled, offers a temporary, draggable screenshot preview in the pill. |
| Notifications | Separate switches let Home display Windows notifications, show new ones in the pill, or find login codes locally. Each needs notification access. The Home switch enables Win+N when the Windows key integration is active. |
| Screen time | Adds a bar widget and saves daily foreground time by app on this PC. |
| Start and search | Separate switches show recent files from Windows, search local files or add web results. Web queries go to your browser when you open a result. |
| AI limits | Reads usage data from selected local sources such as Codex session files, T3 Code caches, the Claude app or a JSON file. See below for Claude Code and HTTPS sources. |
| Notifications → Agents | Reads local T3 Code thread titles and status so you can open threads that need attention. |

Login code suggestions are temporary. While a suggestion is active, Desktop Bar keeps the code and matching copies out of its history. A code you copy still goes to the Windows clipboard. Other clipboard contents can include sensitive data. Clearing Stash keeps pinned items, which you can delete individually.

Selecting **AI limits → Claude Code** replaces the Claude Code status line with a local Desktop Bar command. The command saves usage percentages and reset times for the five-hour and seven-day windows. Disconnecting or uninstalling restores the previous status line if the Desktop Bar command is still in place.

### Online sources

No feeds are configured by default. Once you add a source, Desktop Bar refreshes it in the background until you remove it.

| Source | What goes online |
| --- | --- |
| Weather and accounts → Weather | Press Enter to send a town search to [Open-Meteo](https://open-meteo.com/). Choosing a town enables forecasts using its coordinates, refreshed every 30 minutes. |
| Weather and accounts → GitHub | Press Enter to load public contributions for the username you entered. Refreshes hourly. |
| Weather and accounts → Calendars | Downloads each calendar from its supplied HTTPS address every 30 minutes. Local calendar entries stay on this PC. |
| AI limits → Something else | Desktop Bar fetches usage data from the HTTPS address you enter. A local JSON file works offline. |

### Local storage

**Settings → Privacy → Open folder** opens `%LOCALAPPDATA%\DesktopBar`. Set `DESKTOP_BAR_HOME` to use a separate folder. Saved data is unencrypted. Keep private feed URLs and any access tokens in them out of shared copies of `config.toml`.

| Files | Contents |
| --- | --- |
| `config.toml`, `todos.json`, `events.json` | Preferences, pins, configured sources, to-dos and local calendar entries |
| `taskbar.txt`, `timer.json` | Temporary taskbar and timer recovery state |
| `stash.json`, `stash/`, `screen.json` | Optional clipboard history, copied images and per-app time |
| `calendars/` | Cached copies of subscribed calendars |
| `claude-statusline.json`, `claude.json` | Claude Code status-line backup and usage limits |

Turning off history stops new entries. Previously saved files can remain. The uninstaller offers to remove local data.

## Build from source

Use the stable Rust MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. From the repository root, run

```powershell
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=/build"
cargo build --release --locked -p desktop-bar-shell
.\target\release\desktop-bar.exe --try
```

See the [changes](CHANGELOG.md), [design notes](docs/DESIGN.md) and [development checks](CONTRIBUTING.md).

## License

Desktop Bar is distributed under [GNU GPL version 3](LICENSE). Weather data by [Open-Meteo](https://open-meteo.com/) under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). See [credits and component licenses](NOTICE.md) for the source of this fork and the licenses of the reusable crates.
