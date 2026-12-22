feature: `croft update` reads a remote croft ELF's embedded build time with small HTTP Range requests and atomically replaces the running executable in place when the remote build is newer.
feature: Five minutes after startup, croft checks that remote ELF and shows an Update / Ignore popup with the new version and its Beijing compile time when a newer build is available.
feature: The Settings gear menu now has an Update item that checks for a newer remote croft build immediately, reporting the new version in the update popup or saying croft is already the latest version in the status bar.
feature: Clicking Update keeps the update card open with download progress and failure states; the status bar also shows progress, and Ignore closes the card while the status bar keeps tracking the update.
feature: The Command Palette now has an Update command: typing `update` and pressing Enter checks for a newer remote croft build immediately.
fix: Manual Update checks from the Settings gear and the Command Palette now always show a popup: a No Update card when croft is already the latest version, or an Update Check Failed card with the reason, instead of reporting only in the status bar.
fix: Remote update, update-progress, and update-check cards now display centered on the screen.
