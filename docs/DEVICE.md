# On a device

What cannot be checked on the build machine. Each line: what to do, what should happen.
When something fails, Settings → Advanced → Log has the app's own account of it; copy it.

## Installing

- Android: the APK from the `build` workflow (artifact `axon-android`), or a local build.
- Windows: the installer from the `build` workflow (artifact `axon-windows`).

## Both

1. First start shows the setup: language, model service, key. After "Start", the four
   tabs appear.
2. Chat: a message gets a streamed reply.
3. Settings → Mail: add an account (app password). The state turns to "connected".
4. Send yourself a mail that needs an answer today. Within a minute a notification
   arrives, written by the assistant; the brief in the app opens the original.
5. Tasks: add "in 2 minutes: tell me the time". It fires and notifies.
6. Switch the language in Settings: every text changes, including the next notification.

## Android

1. On first start the system asks for notification permission; a permanent "Axon"
   notification appears (the foreground service).
2. Swipe the app away from the recent apps. Step 4 and 5 above still work.
3. Settings → "Working while the phone sleeps" → allow. Lock the phone for 30 minutes,
   send a mail: it should still arrive within a few minutes. Without the permission
   Android may hold it back until the phone wakes.
4. Reboot the phone and do not open the app: the permanent notification comes back, and
   a mail still produces a notification.
5. Known gap: a task due while the phone is in deep sleep can fire late; exact alarms
   are not wired yet.

## Windows

1. Closing the window leaves Axon in the tray; the tray icon reopens it; "Quit" ends it.
2. Starting it a second time shows the first window instead of a second one.
3. Settings → "Start Axon when the computer starts": after a restart it is in the tray
   without a window.
4. A notification appears as a Windows toast while the window is closed.

## Not verified anywhere yet

- Mail against real servers: implicit TLS and STARTTLS, servers without IDLE, reconnect
  after the network drops.
- The model ids in crates/host/presets.toml against each provider's current list.
