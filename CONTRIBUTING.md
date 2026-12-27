# Working on Desktop Bar

Read the [design notes](docs/DESIGN.md) for how the Windows shell, compositor and input windows fit together. The [README](README.md) lists build prerequisites and taskbar recovery commands.

## Build and check

```powershell
cargo build --locked -p desktop-bar-shell --profile fast
.\target\fast\desktop-bar.exe --try
```

For an isolated profile, set `$env:DESKTOP_BAR_HOME` to an empty folder before launching. Use the same environment to run `--quit`. Trial mode leaves the native taskbar and shortcuts active.

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Some platform tests are marked ignored because they interact with the real Windows desktop or need a particular machine setup. Read their annotations before running them.

## Check a visual change

The renderer uses sample data and draws directly to files. Check both themes, fractional scaling and a translation with longer labels. Watch for text overflow reported on stderr.

```powershell
.\target\fast\desktop-bar.exe --render bar bar.png
.\target\fast\desktop-bar.exe --render bar light.png light scale=1.25
.\target\fast\desktop-bar.exe --render settings-privacy privacy.png de
.\target\fast\desktop-bar.exe --render layers parts bar bar-full
```

Check actual focus, keyboard navigation and animations in a trial session as well. For quantitative layout checks, compare the first and last edges in `parts\layers.json`. The optional Show Desktop corner has its own placement.

## Code conventions

- Put platform-independent decisions and regression tests in `core`. Keep unsafe code close to the Windows interfaces it calls.
- Route UI strings through `tr` and update the dictionaries under `crates/core/src/lang`.
- Keep hidden surfaces idle and make every animation safe to interrupt.
- Preserve Explorer's recovery path if a display disappears or an operation fails.
- Keep search, clipboard, window and media information out of persistent logs. Document any change to local storage or network behavior.
