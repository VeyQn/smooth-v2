# Desktop Bar

A floating taskbar for Windows 11, written in Rust. Pin apps, switch windows, open quick settings and keep a local calendar and to-do list. Each monitor gets its own centered bar. The bar has no drop shadow.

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

Click an app to bring it forward. Clicking its icon again cycles its windows, or minimizes it if it has only one. Hover to pick a specific window. Under **Settings → Bar**, choose the screen edge, which apps to show on each screen and when the bar hides.

## Privacy

Desktop Bar has no analytics, automatic update checks, account integration or activity history. Windows handles clipboard history and notifications. The bar reads the clipboard only for an explicit paste. It does not store screenshots, notification contents, screen time or search history.

The shell uses live Windows information to list apps, display windows and tray icons, show system load and indicate microphone or camera use. It does not record audio or video. Installing the app or enabling startup adds the corresponding Windows entries.

Three optional features start **off**.

| Setting | What enabling it does |
| --- | --- |
| Music | Reads current playback and media controls from Windows. |
| Find files | Queries the Windows search index for matching files. |
| Web search | Adds browser actions to search. Opening a web result sends it to the browser. |

**Settings → Privacy → Open folder** opens `%LOCALAPPDATA%\DesktopBar`. It holds settings and pins in `config.toml`, to-dos in `todos.json` and calendar entries in `events.json`. These are plain text. A temporary `taskbar.txt` records Explorer's taskbar state for recovery. Set `DESKTOP_BAR_HOME` to use a separate folder. This version leaves earlier installations and their data alone.

## Build from source

Use the stable Rust MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. From the repository root, run

```powershell
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=/build"
cargo build --release --locked -p desktop-bar-shell
.\target\release\desktop-bar.exe --try
```

See the [changes](CHANGELOG.md), [design notes](docs/DESIGN.md) and [development checks](CONTRIBUTING.md).

## License

Desktop Bar is distributed under [GNU GPL version 3](LICENSE). See [credits and component licenses](NOTICE.md) for the source of this fork and the licenses of the reusable crates.
