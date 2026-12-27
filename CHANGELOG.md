# Changes

## 0.8.2

Modified on 2026-12-27 from version 0.8.1.

- Preserve the previous window when a third app briefly takes focus while Alt+Tab is held. Activating that third app normally still moves it to the front of the list.

## 0.8.1

Modified on 2026-12-27 from version 0.8.0.

- Order Alt+Tab by recent foreground use. Always-on-top windows are available without taking priority just because they float above another app.
- Show separate bar buttons for browser profiles, floating browser previews, hosted apps and windows with distinct icons. Prefer the window’s own artwork and preserve custom icon choices.
- Protect other profiles in a shared process by offering window-level close actions and hiding End task.
- Give previews opaque backgrounds. Clear stale thumbnails when switching or filtering windows, and show fallback icons only when Windows cannot provide a preview.

## 0.8.0

Modified on 2026-12-27 from version 0.7.0.

- Restore music controls and enable the spectrum by default for new configurations. Seven bands respond to live playback through WASAPI loopback. Audio stays in memory and the analyzer never opens a microphone.
- Make quick Alt+Tab taps switch windows even if Alt is released before the picker appears. Keep a stationary pointer from changing the selection.
- Keep Windows in charge of snipping and its keyboard shortcuts. Opening the native snipping overlay no longer triggers bar auto-hide.
- Restore optional clipboard history, draggable screenshot previews, Windows notifications, local login code suggestions, screen time and recent files. These features start off. Win+V and Win+N stay with Windows until their corresponding features are enabled.
- Restore optional weather, public GitHub contributions, subscribed calendars, AI usage limits and T3 Code agent alerts. Town and GitHub searches require Enter. The Claude Code integration backs up the previous status line and restores it on disconnect or uninstall if still in use.
- Restore manual display names and Home tabs. Keep long task and calendar lists scrollable. Add translated privacy controls and explanations across all supported languages.

See the [privacy and storage guide](README.md#privacy) for defaults and the files each feature uses.

## 0.7.0

Modified on 2026-12-27 from version 0.6.0.

- Center the full visible row on each screen, including when a panel expands or widgets stop fitting. Keep fractional coordinates through layout and reserve stable space for changing numbers.
- Remove drop shadows from the floating bar. Keep shadows on separate panels and menus.
- Make the full app button clickable. Use the current foreground and minimized state when switching windows, skip closed windows and ignore hidden popups.
- Slide the bar vertically during hide and reveal. Delay hiding on brief overlaps and let a change of direction continue from the current position.
- Restore the bar after Show Desktop and display changes. Keep the other screens clickable when a game covers one display. Wrap window previews to fit smaller screens.
- Give Desktop Bar its own executable, Windows identity and settings folder. Remove promotional links and automatic update checks.
- Remove clipboard and screenshot history, notification scanning, usage tracking, recent-app history and external data integrations. Leave Win+V and Win+N to Windows. Make music controls, file search and browser search opt-in.
- Keep settings, pins, to-dos and calendar entries locally. Improve recovery if a display or the shell fails to start.

Earlier changes are in the repository history.
