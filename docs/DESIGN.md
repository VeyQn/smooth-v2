# How Desktop Bar works

## Design goals

1. Save Explorer's state before hiding its taskbar. Keep the recovery process independent of the main shell.
2. Sleep in `GetMessageW` between events. Poll only the information needed by the visible widgets.
3. Run animations on the Windows compositor so a busy application thread can still show smooth motion.
4. Keep decisions that do not need Windows in `core` and cover them with tests.
5. Leave other processes and system files untouched.

## Crates

```
motion   springs; no dependencies            ┐
shapes   colours, palettes, rectangles       ├ MIT or Apache-2.0, usable on their own
compose  glass, text, small moving parts     ┘
core     settings, dates, search, parsers, which button belongs to which window
platform windows, keys, sound, media, network, taskbar, tray
shell    state, views, input, and the loop that ties them together
```

`compose` knows nothing about the shell, `platform` draws nothing, and `core` has no Windows in it.

## One screen

Each monitor has a pair of windows covering it. The display window shows the tree of visuals and lets clicks pass through.
The transparent input window has a region cut to the bar and panels. Clicks elsewhere reach the desktop or the application underneath.
The two windows stay out of the task switcher. The window manager supplies live thumbnails through `compose/thumbs.rs`.

The row layout works in device-independent pixels. After fitting the panels and discarding any optional widgets that no longer fit,
it centers the visible span on each monitor. Fractional positions survive until conversion to physical pixels. A separate
Show Desktop corner stays at the screen edge. Each application owns the full width of its slot, including the gap between icons.
The identity of the pressed application survives changes to the accessible label while the pointer is down.

## Glass

A `Glass` shares its position, size and corner radius across its backdrop, tint, rim and content. The drop shadow is disabled
on floating bar items. An expanded panel can enable it, and returning to the bar disables it again. With floating panels enabled,
the bar stays in place while the panel opens separately.

The live backdrop samples the windows behind the shell. The wallpaper option shows a blurred image instead. Solid mode also applies
when Windows transparency is off. Menus can overlap panels within the same window, so `Glass::over` adds a second blur there.

## Movement

`motion` describes springs by angular frequency and damping, and keeps an exact model of each one that runs. When a movement is
interrupted, the model supplies the position and the velocity at that moment and the next spring starts from there. This avoids asking
the compositor, whose answer would be a frame old.

Each bar item sits in a carrier (`compose/play.rs`). Hide and reveal move it vertically at a constant width. A reversal
uses the current position without replaying the entrance delay. App icons use separate layers for movement along the bar,
magnification, and click feedback. A button's highlight follows its own animation. Windows' reduced-motion setting takes precedence.

## Painting

Views draw with Direct2D and record clickable regions, accessible names and animated elements at the same time. Hit testing,
keyboard focus and screen readers use that record. Long views paint the visible strips. Each surface subscribes to a set of
topics, so a clock tick can update the time without repainting app icons.

Window procedures queue events. The main thread processes them, updates state, paints changed surfaces, publishes accessibility
information and waits again. Keep the dispatcher queue alive for the lifetime of that thread. A sent Windows message can run a
window procedure without returning from `GetMessageW`, so the procedure also posts a wake-up message.

File queries, icon loading, media sessions and system controls use background workers. File search is opt-in. Search file icons
have their own cache keys so closing Start can discard them without evicting pinned icons. Late replies for closed searches are ignored.

## Keys

The low-level keyboard hook has a thread to itself and only runs a small state machine (`platform/keys.rs`, tested key by key). If the hook did
not return within the time Windows allows, it would be removed without notice, so nothing else may happen there. The machine also compares
its idea of the held keys with the real one, since key releases disappear behind the lock screen and administrator prompts. And a release always
goes where its press went: if Windows saw Ctrl go down and not come up, it would stay down for every program.

Windows opens its own Start when Win is released and no other key came in between, so a key without a meaning is slipped in. While some games
run, even minimised, Windows takes no keys from other programs. That is tried out at every press of Win. If it fails, Windows never hears
that Win is down, and what it would have done with Win+E and the like is done by the shell (`Key::Native`). In a game only Win on its own and Alt+Tab
are taken, everything else stays with Windows.

Not everything that changes the volume is a key. A gesture on the touchpad goes straight to Explorer, which shows its bubble. When that window
appears and the volume changes at the same moment, the window is hidden and the pill speaks instead (`core/bubble.rs`). One without the other is
somebody else's business: a program that sets the volume by itself, or the brightness, which has the same window.

## Window activation

A bar click reads the current foreground window, its root owner and the minimized state before deciding whether to launch,
raise, cycle or minimize. A closed handle is discarded. A visible, activatable dialog can receive focus on behalf of its owner.
An invisible or cloaked last-active popup must not divert the click.

Start and search prefer an existing window. For a launch, `App::expect` records the current keyboard owner and visible windows.
If a new window appears or flashes while the previous owner still has focus, the shell can bring it forward. An explicit selection
cancels the pending handoff. Windows ultimately controls which applications may take foreground focus.

## Taskbar

1. `hide` writes the current state of the taskbar to `taskbar.txt`, then sets it to hide itself and hides its windows. While the file
   exists there is something to put back.
2. The guard process waits for the main one to end, for whatever reason, and puts it back. It is started by an intermediate process that ends at once,
   so it does not belong to the process tree of the main one and “End process tree” does not reach it.
   If Explorer is down at that moment, the guard keeps trying for ten minutes.
3. If both die, the next start (or `desktop-bar --restore`) finds the file.
4. If Explorer restarts, it broadcasts `TaskbarCreated`. The new taskbar is hidden again.

Whoever asks Explorer for something waits for its answer. That is what the thread `taskbar` is for: the interface only ever leaves a
request there and goes on, even if Explorer never answers. On the way out it waits two seconds, and leaves the rest to the guard.

The bar reserves its strip as an ordinary app bar, so maximised windows end above it. A bar that hides by itself reserves nothing.
When our tray host forwards an app bar message to Explorer, it re-allocates the shared `APPBARDATA` block for Explorer's process and
copies Explorer's updated rectangle back, so in-process, elevated, and third-party app bars work without spawning helper processes.

## Hiding and recovery

Each monitor can show the whole row, a single central pill, a panel or nothing. The input region follows that choice. In
covered mode a brief overlap must last 120 ms before it hides the bar. Explicit hiding and fullscreen coverage take effect
immediately. The hot edge restores the bar unless a fullscreen application needs the edge itself.

A fullscreen game suspends pointer input on the covered screen. The other screens remain interactive. When Show Desktop puts
the desktop above an application, that application no longer counts as covering the bar.

A display change builds a complete replacement set before dropping the previous overlays. If the display list is temporarily empty,
the shell retries. After three failures during a normal session it gives control back to Explorer. Only a successful rebuild may
take over again.

## Moving windows

A preview dragged out of the bar becomes a card of its own (`Overlay::haul`). It follows the pointer without a spring, on every
screen it touches, so between two screens each shows its part. The outline is where the window will go; no outline means that
letting go changes nothing: over the bar, over the place the preview came from, or on the same screen for a maximised window.

`wins::landing` works that out from the window as it is now, and `wins::move_to` does it. An ordinary window keeps its size,
corrected for the scale of the other screen, and its invisible edges do not count. A maximised one has to be restored first:
Windows keeps it on its screen otherwise. Everything is posted, never sent, so a program that hangs cannot take the bar with it.

The live picture is moved, not registered again, or it would blink with every step of the mouse.

## Notification-area icons

Programs send their icons to the window of class `Shell_TrayWnd`. Desktop Bar has one of the same name in front of Explorer's, reads each request, and
passes it on unchanged, so Explorer stays up to date and takes over without a gap when Desktop Bar ends. The layout of those requests is
not documented by Microsoft; the notes of the [ManagedShell](https://github.com/cairoshell/ManagedShell) project (Apache-2.0) were the source.
The parser accepts any bytes without panicking.

## Uninstalling

Windows has a list of apps and a list of uninstallers, and nothing that ties one to the other. `core/removal.rs` does, by the name without its
version, the program the entry shows as its icon, and the folder. A folder that holds several entries proves nothing, and two entries that fit equally
well are none. Then, and for everything without an entry, the menu leads to *Installed apps* in the settings of Windows.

Packages are removed by Windows directly, games by Steam, and the rest by their own uninstaller. Quite a few of those ask nothing, so Desktop Bar does, and
names what the entry says: “Git”, not the “Git Bash” that was clicked. As uninstallers copy themselves elsewhere and end at once, the end of the
process means nothing. An app counts as gone when its entry is, and only then do its pins go.

## Local data and testing

The [README](../README.md) lists the local files and opt-in features. Invalid settings and lists can be saved as
`.broken.toml` or `.bad` before recovery. The shell writes changes through temporary files and renames them in place.
It keeps no clipboard, screenshot or notification archive.

See [development checks](../CONTRIBUTING.md) for trial mode, static rendering and test commands.
