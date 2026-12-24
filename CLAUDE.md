# lexpad_desktop — conventions

The desktop app for Lexpad, on macOS and Windows: select a word in **any** app, press the
shortcut (⌘⇧L / Ctrl+Shift+L), and a small card shows its meaning while it goes into your
notebook with the sentence you met it in. It is the browser extension's card for the whole
computer. Since 0.2 it is also **the whole Lexpad app** in a window of its own (Today, practice,
the notebook, Lex, Podcasts, Progress, Settings), working offline. Tauri 2: a Rust core (`src-tauri/`),
three small TypeScript pages (`src/`) and the web app's own build (`web/`). It is a client of the
same API as the web app (`lexpad_back`); the connect page and the window's app live in the web app
(`lexpad_front`), and the extension is `lexpad_extension`.

## Three rules that come before everything else

These hold in every repository of this project. Nothing below them overrides
them, and no deadline is a reason to bend one.

- **Never hard-code a value that belongs in data.** Prices, allowances,
  limits, switches, dates, addresses and keys come from the database, a
  feature flag, the API contract or the environment. A number that genuinely
  has to live in code is a named constant with a comment saying why it cannot
  live anywhere else. A literal dropped into a screen, a handler or a query
  to make something work today is a bug shipped on purpose.
- **Never show anyone fake data.** Sample values, fixtures and stubs exist
  only in test files and are imported only by tests; they are never bundled,
  never returned by a screen or a handler, and never used as a fallback when
  a real call fails. When a call fails, the screen says it failed. Something
  that looks like real data but is not is worse than an error message.
- **Never break what already works.** Do not disable, bypass, comment out or
  quietly weaken existing behaviour to make a new change fit, and do not
  leave a repository in a state where its own gate does not pass. If
  something in the way is genuinely wrong, say so and fix it properly in the
  same change. Every change: builds, lint clean, tests pass, generated code
  regenerated, docs updated.

## Layout

```
src/popup.html, src/popup/       the add-a-word popup (view.ts is the card; tested with happy-dom)
src/panel.html, src/panel/       the menu-bar / tray panel (tested with happy-dom)
src/settings.html, src/settings/ the Settings window
src/styles/tokens.css            the web app's tokens (hex) and faces (src/assets/fonts), for the panel
src/lib/text.ts, script.ts       copied from lexpad_extension; keep them identical
src/lib/compose.ts               the word as saved, and what a capture turns into (tested)
src/lib/backend.ts               the only bridge to the core: typed `invoke` wrappers
src-tauri/src/lib.rs             wiring: shortcut, windows, plugins
src-tauri/src/tray.rs            the menu-bar / tray icon (the 18 pt template at 1x+2x on macOS, tray.ico frame on Windows), right-click menu
src-tauri/src/jump_list.rs       Windows: "Quit Lexpad" in the taskbar button's right-click menu (a Jump List task, `--quit`, both buttons); scripts/jumplist-check.ps1 checks it in CI
src-tauri/src/everywhere.rs      the tray's "Lexpad on your phone…" / "Lexpad everywhere…" row and menu item: GET /me/surfaces (android/ios everUsed), remembered once true (tested)
src-tauri/src/panel.rs           the panel window: placing it from the icon's rect on any monitor (tested), showing, hiding
                                 A blur hides it, except the Windows shell's focus hand-back within 600 ms of opening (the
                                 overflow flyout closing): then it takes the focus back once (`on_blur`, tested; tray CI checks
                                 the panel is still open 3 s after the click)
src-tauri/src/capture/           reading the selection: macos.rs (AX, then ⌘C), windows.rs (UIA, then Ctrl+C)
src-tauri/src/services_macos.rs  "Add to Lexpad" in the macOS Services menu; in the Mac App Store build its first-launch probe
src-tauri/src/services_live.rs   the probe's rules: when ⌘⇧L's service is live, the other copy, giving up (tested)
src-tauri/src/api.rs             the API client: the only holder of tokens (tested with a local server)
src-tauri/src/auth.rs            RFC 8252 sign-in: PKCE, state; lexpad://auth/callback on macOS (kept across a quit), loopback on Windows (tested)
src-tauri/src/signin_macos.rs    whether this bundle registers `lexpad`, and passing a callback to the other Mac copy
src-tauri/src/signin_mas.rs      the Mac App Store copy signs in inside the app: Apple's sheet, the connect page in ASWebAuthenticationSession (SignIn.swift)
scripts/check-mac-dmg.sh         Gatekeeper's checks on a .dmg and its app (stapled tickets, every Mach-O signed); release-mac.sh runs it
src-tauri/src/store.rs           the session in the Keychain / Credential Manager (keyring crate)
src-tauri/src/commands.rs        everything a window may ask; capabilities/*.json say which window may ask what
src-tauri/src/popup.rs           showing, placing and hiding the popup; it grows inside the work area
src-tauri/src/placement.rs       where windows go: the work area of the monitor under the pointer, units per platform (tested)
src-tauri/src/smoke.rs           CI's placement smoke test, only with `--features smoke-test` (never shipped)
src-tauri/src/main_window.rs     Lexpad's window: the web app from web/, its config, navigation lock, place (tested)
src-tauri/src/proxy.rs           what the window may send to the API through the core (tested)
src-tauri/src/export.rs          an export from the window, written as a new file in Downloads (tested)
src-tauri/src/msix.rs            Windows, the Store's package only: start on login as its StartupTask, is_packaged
src-tauri/src/release.rs         the newest desktop versions from lexpad.app/version.json, for the window's update line (tested)
msix/                            the Microsoft Store's MSIX: AppxManifest.xml (Partner Center identity) and Assets/ (icons.py)
scripts/msix.ps1, msix-smoke.ps1 CI: pack the unsigned .msix; install a test-signed copy and check it (README, "Microsoft Store")
src-tauri/src/notify/            notifications: the reminder plan and its yield, the inbox poll and its rules, the film note (film.rs, title.rs) (tested), macos.rs, windows.rs
src-tauri/src/signals.rs         the server's message signals (GET /me/message-signals): phone yield, desktop-only, review ask, ladder (tested)
src-tauri/src/review.rs          the store's own rating dialog: StoreKit (MAS), RequestRateAndReviewAppAsync (MS Store), server-gated (tested)
src-tauri/windows/notify-protocol.wxs  the MSI's lexpad:// registration for clicked toasts (the setup's is in media-open-with.nsh)
web/                             the web app built for the window by scripts/build-web.sh (committed; never edit; PROVENANCE.txt)
src-tauri/Info.plist             LSUIElement (no Dock icon) and the NSServices entry
src-tauri/src/e2e.rs             the local end-to-end test (ignored by default), with scripts/e2e-local.sh
src-tauri/src/e2e_main.rs        the window's end-to-end test (ignored), with scripts/e2e-main.{sh,mjs}
docs/e2e/                        the last end-to-end run: what ran, screenshots, evidence
docs/screenshots/                the panel in light and dark, and the tray icons (scripts/panel-screenshots.mjs, icons.py --preview)
scripts/icons.py                 every icon, drawn from icons-src/lexpad-icon-v3.svg, the owner's v3 icon of 22 Nov
                                 2026, as on iPhone and Android (`pnpm icons`; delete the icons/android and icons/ios
                                 that `tauri icon` adds); after `tauri icon` it rewrites icon.ico (BMP layers 16-96 px,
                                 PNG 256, planes 1) and icon.icns (each size drawn on its own, 16/32 px hinted; iconutil).
                                 The panel's and the card's inline marks are the same v3 mark. Menu-bar templates for
                                 16/18/22 pt slots (`tray-template-<n>[@2x].png`, one colour) and tray.ico: no play
                                 triangle under 22 px (uiux 2026-11-29-desktop-next §3.9); `--tray` redraws only those
scripts/installer_art.py         the installers' pictures from the same mark (`pnpm installer-art`) into
                                 src-tauri/installer/: dmg-background.png (660x400 pt drawn at 2x, 144 dpi; the window
                                 size and icon places are read from tauri.macos.conf.json `bundle.macOS.dmg`),
                                 nsis-header.bmp 150x57, nsis-sidebar.bmp 164x314, wix-banner.bmp 493x58,
                                 wix-dialog.bmp 493x312 (24-bit BMP), wired in tauri.conf.json / tauri.macos.conf.json
src-tauri/src/text_read.rs       the Reader's words from a photo: Apple's Vision on the Mac (both builds, no entitlement),
                                 `text_languages` / `text_read` / `text_find_page` in the iPhone plugin's shapes; the config's
                                 `textReader: "system"` tells the page; Windows has none, so its page hides photos (tested on
                                 tests/fixtures/text, made by make.py: English, German stored sideways, Japanese)
src-tauri/src/screen_awake.rs    `screen_awake(on)`: the display stays on while a podcast or film plays in any window, each with its own say, a closed one lets go (macOS IOPM assertion, Windows SetThreadExecutionState on its own thread; tested)
src-tauri/src/window_visible.rs  Windows: `lexpad:window-visible {visible}` to Lexpad's window and the Player on minimise and restore (tested)
scripts/icon-check.ps1           CI: the exe's icon layers, the shortcuts, and what Explorer draws at each size
docs/windows-manual-test.md      the Windows checklist, since Windows cannot run here
src-tauri/src/media/             the video player's media engine (see "The video player's engine" below)
src-tauri/src/media/commands.rs  the player's commands (typed for the page in src/lib/media/api.ts)
src-tauri/src/media/bookmarks.rs the Mac App Store build's security-scoped bookmarks for Continue watching (tested)
src-tauri/src/media/history.rs   the history as the windows list it (`media_recent`), "Find the file…" (`media_relink`), removing (tested, measured)
src-tauri/src/media/covers.rs    the Player tab's covers: a still at the stop up to 1920 px, kept on disk by resume key (tested)
src-tauri/src/word_queue.rs      words saved before they can reach the account (signed out, offline), sent after sign-in (tested)
src-tauri/src/player_dev.rs      the engine's development page's window, only with `--features player-dev` (never shipped)
src/lib/media/                   the page side: api.ts (typed commands), stream.ts (MSE), cues.ts (subtitle timing, tested)
src/player-dev.html, player-dev/ the development page (LEXPAD_PLAYER_DEV=1 + feature player-dev): <video> + MSE + 3 subtitle tracks
src-tauri/src/player_window.rs   the Lexpad Player's window (the web app's /player), the mini player, its Windows taskbar button, the doors (tested)
src-tauri/src/video_hint.rs      the shortcut card's hint when a video app is in front: the apps' names, once per app per 14 days, 3 in all (tested)
src/panel/watch.ts               the panel's "Watch a video…" / "Continue {title}" row (tested); src/lib/videoTitle.ts is lexpad_front's title parser, keep them identical
src-tauri/src/app_menu.rs        the two windows: where Lexpad opens, ⌘1 / ⌘2, the macOS menu bar's Playback, Subtitles and Window menus, greyed with no film (tested)
src-tauri/src/line_tools.rs      the Player's Say it back needs: the webview's microphone answer, the privacy settings by name (tested)
src-tauri/Lexpad.entitlements    the dmg's one entitlement, the microphone (hardened runtime; mas_bundle.rs tests it)
src-tauri/src/launch.rs          the launch table A–G (`first_window`, tested): Lexpad's Player tab unless the learner chose Today (Home)
src-tauri/src/clip.rs            the bundled one-minute clip: its languages, the two tracks it plays with, staging (tested)
src-tauri/clip/                  the clip (Tears of Steel, CC BY 3.0, CREDITS.txt) and its official subtitles, bundled as resources
src-tauri/fixtures/settings/     settings.json as 0.2.4 and 0.3.29 wrote them, for the migration tests
docs/player-dock-icon.md         why the Player shares Lexpad's Dock tile on macOS (phase 1)
scripts/ffmpeg/                  the bundled LGPL FFmpeg: versions.env (pinned), build-macos.sh, fetch-prebuilt.sh, check-lgpl.sh
scripts/media-samples.sh         the player's test matrix (synthetic clips and subtitles; local only, never committed)
scripts/player-bench.sh          start-up, seek latency, CPU and memory on this Mac, through the development page
src-tauri/windows/media-open-with.nsh  the installer's "Open with Lexpad" and Default Apps entry (never the default by itself)
docs/ffmpeg.md                   FFmpeg's licence (LGPL only), sources, builds, and how to update it
docs/mac-app-store-plan.md       the Mac App Store build: decisions, differences from the dmg, review risks
docs/mac-app-store-owner-steps.md  what the owner does for it, the listing text, what is left
src-tauri/tauri.mas.conf.json    the Mac App Store overlay (app.lexpad.ios, no private API, macOS 13, Info.mas.plist)
src-tauri/Info.mas.plist         Info.plist + the Services key ⌘⇧L, subtitles as related items, export answer (mas_bundle.rs tests it)
src-tauri/mas/                   its entitlements (app, FFmpeg helpers) and privacy manifest
src-tauri/src/appstore.rs        Apple's in-app purchase commands (store_*), the bridge to swift/LexpadStore (tested)
src-tauri/swift/LexpadStore/     StoreKit 2 and related items in Swift, built by build.rs for `mas`; Harness/ for the StoreKit test
src-tauri/src/login_item_macos.rs  start on login through SMAppService (mas only)
scripts/release-mas.sh           build, sign, check, package, validate, upload the Mac App Store copy (--local: a sandboxed test copy)
scripts/mas-signing-setup.sh     the Mac App Store certificates and profile through the API (--apply, owner's yes first)
scripts/mas-storekit-test.sh     the purchase bridge against StoreKit's local test store (headless)
scripts/mas-smoke.sh             the sandboxed copy end to end; opens windows, so only with the screen free
scripts/mas-firstrun-test.sh     a fresh install's first launch: ⌘⇧L's service live with no relaunch (no window)
scripts/mas-asc-listing.py       the macOS version, listing text and review details in App Store Connect (--apply; never submits)
```

## Lexpad's window (0.2): the design

- **The web app, bundled, never loaded from app.lexpad.app.** Like the Android shell, the app
  ships a build of `lexpad_front` (`LEXPAD_TARGET=native`, made by `scripts/build-web.sh` into
  `web/`, copied beside the small pages by `vite.config.ts`). It runs offline from its own
  IndexedDB (reads local first, writes to the outbox, sync when online), and a release says
  exactly which front commit it carries (`web/PROVENANCE.txt`). The web app picks its desktop
  platform (`lib/platform/desktop.ts` in front) when the core has injected
  `window.__LEXPAD_CONFIG` (platform `desktop`) and Tauri's IPC is there.
- **The core stays the only holder of tokens.** The window never gets a session of its own: every
  API call goes to the core (`api_fetch`), which checks it (`proxy.rs`: the API's own origin under
  `/api/v1/`, the client's headers only, no sign-in, refresh, password, other-session or assistant
  calls; the activity headers `X-Lexpad-Surface` / `X-Lexpad-Context` / `X-Lexpad-App-Session` only
  when well formed, and a surface only when it is the desktop app's own, `desktop.`…; one other
  shape, a GET of the podcast audio proxy `/podcast-audio/<id>/a.<ext>?t=<token>` with at most a
  `Range`, `proxy::Kind::PodcastAudio`, goes through `Api::forward_audio` with no session and no
  redirect followed) and sends it with the desktop app's own delegated session from the credential store,
  refreshing it single-flight, streaming the body back over a channel. No server change was
  needed: the delegated session may do everything the app does day to day, and what it may not
  (a password, linking Google or Apple, connecting another client or an assistant) the window
  opens in the browser (`open_in_browser`, a checked same-origin path).
- **Signing in is the same RFC 8252 connect**: the window's sign-in screen is one button that
  runs `connect` (system browser, loopback, PKCE; inside the app in the Mac App Store copy, see
  "The Mac App Store build"). No password is ever typed in the window, and
  Google and Apple accounts work, since their sign-in happens in the real browser.
- **The window may only show the app's own pages** (`is_app_page`); any other address goes to the
  system browser (https and mailto only, `may_open_outside`), never into the window. A clicked link
  (`target="_blank"`, `window.open`) must reach those handlers: the opener plugin is built
  with `open_js_links_on_click(false)`, since its default script cancels such a click and calls
  its own `open_url`, which no window is granted (links did nothing up to 0.3.14). An export
  (Settings → Import & export) is written by the core to Downloads (`export.rs`, `save_export`:
  a plain .json, .csv or .txt name only, always a new file, the name it got goes back to the
  page, which says so in a box under Export with "Show in Finder" / "Show in folder":
  `show_export`, the same checked name, the file selected); never the share sheet, which on a
  Mac cannot keep a file. Anything else the page
  downloads goes to Downloads too, under a free name.
- **Opening it**: Open Lexpad (panel, tray menu), a click on the Dock icon, a second launch, a
  word from the panel (`/words/<id>`, also before the page listens: `main_take_pending`), the
  Player's doors (`open_lexpad`, with the door's `lexpad:arrive`), a
  clicked notification, and at start when the learner asks (Settings). "Open Lexpad in my
  browser instead" sends all of those to the browser. The window is made when opened and
  destroyed when closed; its place is remembered and brought back inside the work area.
- **Settings live in the app's Settings**: "This computer" (`/settings/desktop` in the web app,
  shown only on the desktop platform) holds the shortcut, the quick-add notebook, Accessibility,
  notifications, start-up and the version, through the core's commands. The small Settings
  window stays as the fallback for a signed-out app and the first run, and for someone who
  prefers the browser; tray "Settings…" opens the window's page when signed in.
- **Notifications** (`notify/`): the daily reminder's plan is the web app's own
  (`sync/reminder.ts`, real counts only), handed to the core (`schedule_reminders`), kept in
  `settings.json` (`reminderPlan`, with the account that made it, `reminderPlanAccount`: it rings
  only while that learner is signed in here, and signing out forgets it and clears the system's
  reminders; while no plan was ever handed to this build, an update from 0.3.x, the system's
  reminders are left as they are, `notify::Held::Untouched`) and given to the system
  (UNUserNotificationCenter / scheduled toasts) so it arrives with the window shut. The core alone
  decides the yield: while a phone of the account takes the server's reminders (`GET
/me/message-signals`, `signals.rs`, `phoneTakesReminders`, read at start, every 6 h and 10
  minutes before each reminder fires; a failed read forgets the answer, and one older than 24 h or
  dated ahead of the clock is not used) the daily
  reminder (ids 1–3) and the streak nudge (8) are left out here (`notify::effective`) and come
  back when it stops, with the window shut too; no answer keeps the plan. The window must hand
  over its whole plan (front request: `sync/reminder.ts` does not yield on desktop). Only
  `schedule_reminders` (the window planning the learner's reminder) may bring up macOS's
  permission prompt; a sign-in, the planner and the inbox only read the permission. The server's messages (gifts, announcements, come-back notes) cannot
  come through Firebase here, so the core reads the inbox (`GET /notifications`) at start and
  every 30 minutes and pops up only what `pick` lets through (see its doc: unread, fresh,
  product news only when allowed, a note about the plan only when its row says `popUp`, a
  come-back note only when desktop is the account's only install (`desktopOnly`), its row
  says `popUp`, it is under 48 h old and newer than this build's first read (`comeback_since`), nothing but account notes in the quiet hours 21:30–08:30, not already popped
  elsewhere). A click opens the notification's own place (`open_click`): Lexpad's window on the
  row's `tapPath` (else its old `link`, else Today), only when it is a plain path to one of the
  app's ordinary pages (`click_path`, `CLICK_PAGES`: never a sign-in, connect or password flow,
  also for a `lexpad://` address from elsewhere), or the Player on a film (`/player/continue/<resume key>`), and sends the row's
  `sid` to `POST /push/opened`. Windows toasts are protocol activations
  (`lexpad://notify/?path=…&sid=…`, registered by the setup, the MSI and the MSIX; a copy without
  the registration keeps the old toast); the address reaches the running copy through the
  single-instance hand-over (`click_in_args`). "N minutes left in {film}" (`notify/film.rs`) is
  planned in the core from Continue watching (once a week, twice per film ever, never in the
  quiet hours, words counted per film in `media-resume.json` for the film whose position was
  saved last), shown only when the server grants it a slot in the learner's budget (`POST
/me/message-slots`, asked 2 minutes before it fires, or up to 10 minutes late after a sleep, and
  shown at once when granted that late; its `sid` goes with the click; refused or unanswered, that
  moment is skipped; the planner sleeps in one-minute ticks against the wall clock, since a timer
  stops while the computer sleeps), its title from `notify/title.rs`,
  the Rust copy of `videoTitle.ts` (shared cases in `fixtures/video-titles.json`). A moved film
  opens Player home with `player:film-missing` / `player_take_film_missing`. The store's own
  rating dialog (`review_request`, `review.rs`, any contract `kind` of 1–16 letters) opens only in the Mac App Store build (StoreKit)
  and the Microsoft Store build (`RequestRateAndReviewAppAsync`), when the server says
  `reviewAsk.eligible`, after `POST /me/review-asks`. A message's own button that opens an
  address goes through `window.open`, so `on_new_window` hands it to the system browser.
- **A newer version is said on Today** (`release.rs`, command `latest_release`, front
  `lib/updates.ts`): the updater is off, so the window asks the core about once a day, after a
  sync, and the core reads the desktop section of `lexpad.app/version.json` (a fixed address,
  no session, the usual User-Agent; `LEXPAD_SITE_ORIGIN` at build time for a test). The landing's
  `scripts/features.py` writes that section from `DESKTOP_VERSIONS` and `MS_STORE_VERSION`, so
  a release that moves those moves the notice (README, "Release steps" 4 and 5). The core
  returns versions and download pages with `os` and `install` (`msix::is_packaged`: store or
  direct); the web app decides what to offer (a Store copy only hears of a version the Store
  serves, Store first) and checks every address. Links leave through `on_new_window`. Offline
  or with the site down nothing is shown and nothing breaks.
- **Accessibility after an update**: up to 0.3.2 the Mac build was ad-hoc signed, a new code
  identity each release, and macOS stopped applying the old grant while the switch still looked
  on. From 0.3.3 `scripts/release-mac.sh` signs with one self-signed certificate, "Lexpad Local
  Signing" (README, "macOS signing"), so the designated requirement is stable and the grant
  survives updates; users updating from ≤0.3.2 remove Lexpad with − and add it again once. The
  first release signed with the Developer ID ("Developer ID Application: Reza Pirighadim
  (6Z95MR26LZ)", 2026-10) changes the designated requirement once more, so every user re-adds
  Lexpad under Accessibility one last time; after that the requirement names the team, not a
  certificate, so a renewed Developer ID certificate keeps the grant. Never make a new local
  certificate while the fallback is in use, and never commit or export a signing key. The core still remembers the version that last had the permission
  (`accessibility_granted_in`) and says so plainly (`permissionStale`), and the card and the
  Settings window ask again every few seconds and on focus while they explain the permission
  (`src/lib/accessibility.ts`), so the hint goes away once it is allowed.

## The video player's engine (branch feat/video-player, 2026-10)

The owner approved a video player in Lexpad's window (memory: lexpad-video-player). The UI is a
page written by us (designed separately); this repository holds the engine.

- **One stream for both webviews.** WKWebView and WebView2 both play H.264 (8-bit 4:2:0) + AAC
  in MP4, so every file becomes that (`media/plan.rs`): `direct` (an MP4 that already is, one
  audio track: served as the file with byte ranges), `remux` (copied into fragmented MP4),
  `audioTranscode` (AC-3, DTS, Opus, MP3... to AAC), `videoTranscode` (HEVC, VP9, AV1, ProRes,
  MPEG-2/4, 10-bit H.264, interlaced: hardware H.264, VideoToolbox / NVENC / QSV / AMF / Media
  Foundation, OpenH264 last; never x264). HEVC/VP9/AV1 are transcoded even where one webview
  could play them: both platforms must behave the same. HDR (PQ, HLG) is tone-mapped to SDR
  BT.709 (zscale + Hable, CPU, capped at 1080p).
- **Volume above 100% on macOS is the engine's** (`Options::boost`, `AudioPlan::gain`): WKWebView
  gives a MediaElementAudioSourceNode only silence for a Media Source stream (proved headlessly
  on macOS 26.6, 31 Oct 2026: a `lexmedia` file by its address is heard, MSE and
  ManagedMediaSource are not), so the page asks `media_open` / `media_set_audio` for `boost`, and
  the run re-encodes the sound `BOOST_GAIN` (2×) louder behind `alimiter` at -1 dBFS (a `Direct`
  MP4 becomes `audioTranscode` while it is on); the element plays it at volume / 2.
  `engine_tests::a_boosted_run_is_twice_as_loud_and_never_clips` checks the levels with the real
  FFmpeg. `media_engine` says `audioBoost`. Windows keeps Web Audio.
- **The bundled FFmpeg is LGPL only** (docs/ffmpeg.md): Tauri sidecars, built on the Mac
  (`scripts/ffmpeg/build-macos.sh`) or fetched pinned for Windows; `check-lgpl.sh` refuses
  anything else. `src-tauri/binaries/` is never committed; a build needs it (Tauri checks
  `externalBin`), so run the script first. Every child process gets CREATE_NO_WINDOW on Windows.
- **The `lexmedia` scheme, not a socket.** `lexmedia://localhost` (macOS),
  `http://lexmedia.localhost` (Windows): `/f/<session>` byte ranges for `direct`,
  `/s/<session>/<run>?from=<offset>` pulls of a run's fragmented MP4 (`media/stream.rs`). A run
  is one FFmpeg from a start time with `-copyts` and a fixed `TIMELINE_OFFSET`, so every run is
  on one timeline; a seek outside the buffer starts a new run. The muxer writes no edit list
  (`-use_editlist 0`): `empty_moov` cannot carry one, and the shift it held for copied H.264
  with B-frames put the picture 83 ms after the sound up to 0.3.39
  (`engine_tests::picture_and_sound_start_together_with_b_frames`). A run holds at most 48 MB the
  page has not pulled, then FFmpeg waits (back-pressure). Only the player windows are answered.
  `/c/<key>/<ms>.jpg` is a history entry's cover (`covers.rs`, below). Lexpad's window is answered
  pictures only (`/t/`, `/c/`, its Player tab); the streams (`/f/`, `/s/`) only the windows that
  play (`protocol::may_load`, tested). The CSP's `connect-src`, `img-src` and `media-src` allow this
  scheme; nothing else was opened.
- **Files by id only.** The core grants what the learner dropped (Tauri's drag-drop event),
  chose (the dialog plugin, called from the core: no window has its commands) or opened with
  Lexpad, plus the videos and subtitles beside a granted video (episodes, matched subtitles).
  A window gets opaque ids; no command takes a path. A granted file that is no longer there says
  `file_gone`, one the system refuses `no_access` (`files::unreachable`), checked before FFmpeg is asked
  (`MediaState::probe`), so the page shows "This file was moved or deleted" or "isn't allowed",
  never "Something went wrong" (owner, 2 Dec 2026). A run that fails once the page has the film to
  within `END_GRACE_S` of its end is the end of the stream (`src/lib/media/stream.ts`, as the
  front's copy).
- **Continue watching after a relaunch in the Mac App Store build** (`media/bookmarks.rs`,
  owner-approved 2 Dec 2026; entitlement `com.apple.security.files.bookmarks.app-scope`, MAS only).
  The sandbox reads a film only while the learner's choice is alive, so each film opened (Open
  panel, drop, Open With) gets an app-scoped security bookmark kept with its history entry
  (`resume::Entry::bookmark`, base64; only while "Remember recent files" is on). Listing the
  history (`history.rs`) stats the plain path first and resolves the bookmark only when that fails
  (after a relaunch the sandbox refuses it): a moved film is found (`Resume::moved_quietly_all`, one
  write for the whole listing, which keeps the order; a stale one is made again), and the file is
  read inside a short access. Each bookmark is resolved once a run (`Bookmarks::learn`, the URL and
  the path kept; `relearn` when the remembered place no longer answers), and the Mac App Store copy
  lists the whole history once in the background at start (`MediaState::warm_up`), since resolving
  is slow: measured 5 Dec 2026 on this Mac, headless with the real NSURL bookmarks, a relaunch's
  first listing of 2000 films takes 6–9 s (about 3–4 ms a bookmark, the system's own work: threads
  did not divide it), 40 films about 0.17 s; the next listing 0.12 s for 2000; every one of 40 films
  moved 0.3 s. The dmg's and Windows' plain listing: 2000 films 25–50 ms, 40 films about 1 ms
  (`history::tests`). `media_open` starts the access
  (counted) and the session's close ends it (`MediaState::close_session`, and on a failed open);
  a Continue watching frame reads inside its own access (`protocol::thumb`), and so does a cover.
  Removing a film from the history (or clearing it) deletes its bookmark. The dmg and Windows keep
  none (`config::MAS`).
- **The history for the Player tab** (uiux `2026-12-05-desktop-player-tab-v3` §3, §7).
  `media_recent({ limit? })`: absent is the panel's 8 (`history::RECENT_DEFAULT`), the Player tab
  asks 2000 (`resume::MAX_ENTRIES`); off the main thread, one listing at a time, never a file's
  contents. `missing` is the one "file still there" flag. `cover` is the still at the stop, up to
  1920 px wide (`/c/<key>/<ms>.jpg`): made by FFmpeg while the film can be read (through the
  frames' gate), and kept on disk by the resume key (`media-covers/<key>/<ms>.jpg`, one frame an
  entry, at most `covers::KEPT_MAX` entries, the newest), made also as a film window's session
  closes (`media_close`, `STOP_FRAME_AFTER`); a moved or deleted film lists the kept frame (none if
  none was made: never a stand-in). Removing an entry or clearing the history deletes its frame;
  entries the history dropped lose theirs at start. `thumb` (320 px) stays for older callers.
- **"Find the file…"** (`media_relink(key)`, Lexpad's window only): the core shows the Open panel
  (the film's own type first, "All files" second; on macOS the videos second), in the folder the
  film was in when it is still there; cancel is `null`. A chosen video takes the entry over
  (`Resume::relink`: place, watched, audio and subtitle choices and offsets, the kept frame; a new
  key when its name or size differ, the old key's data moved across; the list's order kept; a new
  bookmark in the Mac App Store build) and answers `{ entry, same }`, `same` when it is the very
  file (the same resume key).
  Nothing asks the learner anything. `bookmarks::tests` holds the rules with a fake system and
  checks the real NSURL bookmarks headless (a moved film found, a deleted one gone).
- **Subtitles are ours** (`media/subs/`): SRT, WebVTT, ASS/SSA (basic styling kept), mov_text
  through FFmpeg; embedded tracks are copied as raw bytes so old encodings reach the detector
  (chardetng, then encoding_rs); a Persian Windows-1256 track's Arabic yeh/kaf are written as
  Persian. The language comes from the text (whatlang plus a letter check for fa/ar/ur), the
  file name and the container's tag, with a confidence. Picture subtitles (PGS, VobSub) are
  reported as unsupported.
- **Soft subs** (`media/extract.rs`): the first ask for an embedded track reads every text track
  of the file in one FFmpeg pass (`-discard` on the picture and the sound, `-map 0:<index>` per
  track, each to its own file in a temporary folder), kept in memory by path, size and modified
  time (`extract::Cache`, at most 64 tracks), one pass per file at a time. A slow drive is
  waited for while FFmpeg still reports (`-progress`): stopped after `EXTRACT_STALL` of silence
  or `EXTRACT_LIMIT`; the page hears `media:subtitle-progress`. If the pass fails, the asked
  track alone, keeping what it gave. A track flagged forced that is the only one of its language
  with `FULL_TRACK_EVENTS`+ events (mkvmerge's statistics) is reported as not forced (`probe.rs`):
  releases flag their one full subtitle forced so every player shows it. The fixture film is
  `src-tauri/tests/fixtures/media/soft-subs.mkv` (`make-soft-subs.sh`); a real one is checked with
  `LEXPAD_SOFTSUB_FILE=<film> cargo test --lib soft_subs_of_a_real_film -- --ignored --nocapture`.
- **Opening files**: drag and drop on a player window, the open dialog, "Open with Lexpad"
  (macOS `RunEvent::Opened`; Windows argv and the single-instance hand-over). Lexpad never
  becomes the default by itself (macOS rank Alternate; Windows OpenWithProgids only); "Use
  Lexpad for video files" (`media/default_player.rs`) sets it on macOS after the page asked,
  and opens Settings > Default apps on Windows.
- **Words saved without a session** (signed out, offline) wait in `pending-words.json`
  (`word_queue.rs`) and go to the notebook of their language after sign-in; never to a notebook
  of another language. A word saved signed out moves to the account that signs in only within 24 h
  (`may_join`, owner 26 Oct 2026, the same limit as anonymous activity events); an older one, or
  one dated ahead of the clock by more than five minutes, stays on this computer unsent as
  `too_old_to_move` for the learner to discard (`words_discard`) or send on a tap
  (`words_send_one`, to the signed-in account whatever its age, with its own surface). A word saved
  under one account never goes to another (`words_send_one` refuses it: `not_this_account`).
  `player_account` answers `userId` (null signed out), so the Player labels its events with the
  core's account.

## Daily numbers (surface limits, owner 1-2 Nov 2026)

- **What counts.** The server counts every word a desktop session saves: Free 5 a day, Pro 200, on
  two separate numbers, the Player's and the rest of the app's (back PR lexpad_back#83,
  `reports/specs/2026-11-01-surface-limits.md`). It tells them apart by `X-Lexpad-Surface`, so a
  Player surface (`desktop.player…`) is sent on every call whatever the activity answer
  (`Surface::counter`); every other surface stays behind the activity answer as before. The AI cards
  made here have their own number at the same count. Nothing is enforced until the server says so:
  before the release a refusal carries no `surfaceLimit` and everything reads as before.
- **A refusal says why, with the server's numbers.** 429 `daily_limit` is `Failure::DailyLimit`
  (nothing saved); 429 `ai_quota_exceeded` with `surfaceLimit` is `Failure::CardsUsedUp` (the word
  goes in without a meaning). `Api::limit_notice(counter)` keeps the last refusal's numbers
  (`LimitNotice`: kind, surface, per day, left, the learner's midnight, Free or Pro read against GET
  /config `limits`, and Pro's number for a Free account). A window gets `{"failure","notice"}` as
  JSON (`commands::refusal`; `failureOf` / `noticeOf` in `lib/backend.ts`), and
  `src/lib/limits.ts` says it in the owner-approved words. "See Pro" (`open_plan`) opens Settings →
  Plan in Lexpad's window, which sells the way this copy may (Paddle, or Apple's in-app purchase in
  the Mac App Store copy): never a web page.
- **A refused word from the Player is kept, never dropped.** `words_save` and the queue hold it with
  `waiting: daily_limit` and `notBefore` = the learner's midnight (`word_queue::hold_until`), say
  `Queued { reason: daily_limit, notice }`, and send it after midnight like any other. The Player's
  own message is its page's (lexpad_front `features/player`), from that answer.
- **Builds before this one are never refused.** They read any 429 as "AI is not available right
  now" while nothing was saved, so the server refuses a desktop or Player request only from a build
  at or after `surface_limits` `minVersions.desktop`, read per call from the core's
  `User-Agent: Lexpad-Desktop/<version> (…)` (`config::user_agent`); older builds stay dry (counted,
  never refused). Keep that agent's format. On the go-live day the flag is set to the first release
  that carries this branch in all four builds (dmg, Windows exe, MS Store, Mac App Store), with the
  window's web app built from lexpad_front #99 (it keeps a `try_again` word queued; lexpad_back
  RUNBOOK "Daily limits per surface").

## The video player's windows (branch feat/video-player, 2026-10)

- **Closing the Player.** Its page listens for a close (it saves where the video was), so Tauri
  holds every close for it and the page ends with `destroy()` (`core:window:allow-destroy` in
  player.json). If the page never does (a hung webview), the core closes it itself
  (`player_window::CloseGuard`): on a second close request at once, else `CLOSE_FALLBACK` (2 s)
  after the first. Quitting with the Player open (Quit, a shutdown) closes it the same way
  first and quits once it is gone or `QUIT_WAIT` (1.5 s) passed (`close_before_quit`), so its
  last watched minutes and counts are kept; a restart is never held.

The Player's page is the web app's `/player` route (lexpad_front `features/player`), bundled in
`web/` like the rest; this repository holds its window and the app's structure around it (spec
`uiux/specs/2026-10-25-video-player.md` §2, §13, §24).

- **Two windows, one app; the film window only with a film** (owner 5 Dec 2026, one-window model,
  `uiux/2026-12-05-desktop-one-window/round-2/spec.md` §1). Lexpad's window (learning, with its
  Player tab `/watch`) and the film window (`player_window.rs`, label `player`), which exists only
  while a film is open: there is no "Player home" any more. Nothing opens it empty
  (`player_window::route`, tested): a way in with `pick` and no film shows the Open panel from the
  core (`pick_in_core`) and opens the window only for a chosen video (a subtitle alone opens
  nothing); with no `pick` and no film it brings Lexpad's window forward on `/watch`; with a film
  open, `pick` asks the film window's own dialog as before. When it closes (its close button, the
  end summary's Done, the page's `destroy()`) and the app is not quitting, Lexpad's window comes
  forward (opened if closed) on `/watch` (`lexpad_after_film`, tested). It uses the same bundled
  build, configuration script, navigation lock and session rule as Lexpad's window, started on
  `#/player` by its initialization script (`?from=app|file|pick` says how it was opened). Frameless: on macOS the traffic lights sit at (18, 18) over the page
  and hide with the player's chrome (`player_buttons`); on Windows the page draws the caption
  buttons. 72% of the work area at 16:9, its place remembered (`player_window` in settings.json).
  The mini player is the same window made 448×252 and kept on top, in the screen's corner, and
  back again (one decoder, one stream). Full screen is the system's (macOS space, Windows
  borderless).
- **Each opens the other.** The learning window's Player tab (its rail's "Player", second
  under Today since 0.3.20; the route is `/watch`) and Today's "Learn from what you
  watch" card open the film window (`open_player`, with `pick` for the Open panel or a Continue
  watching `file_id`; Ctrl+O on Windows, the menu's ⌘O on macOS);
  the film window's "Lexpad" button and "See it in your notebook" open the learning window at a
  checked app path (`open_lexpad`). ⌘1 / ⌘2 are the Window menu's items on macOS; on Windows
  each page answers Ctrl+1 / Ctrl+2 (`open_window`): ⌘2 brings the film window forward, or with
  no film opens the Player tab. Files opened from the system and drops on either window open the
  film window. The Player tab may call `player_home` and `player_home_note_seen` (main.json) for
  the one-time note, which moved there. `open_player({ fileId, at? })`: `at` (seconds, finite, 0 to a week;
  `check_at`) is where the film starts ("Start over": 0), absent where it stopped. The film window
  gets it as `player_take_film` / `player:play-film` `{ fileId, at? }`; `player_take_play` /
  `player:play` (the bare id) stay for pages from before.
- **The Player's doors to Lexpad say so** (uiux `2026-11-16-player-polish` §4, owner-approved
  16 Nov 2026): `open_lexpad` takes an optional `from` (the Player's door: `topbar`,
  `home_card`, `words`, `key`…; checked by `main_window::Arrival::new`, short lower-case names
  only) and `film` (whether a film is open there; the Player pauses it first). The learning window
  hears `lexpad:arrive {from, film}` at once if it is open (the menu's ⌘1 with the Player in front
  goes through the Player's page, `player:menu` "lexpad", so it pauses and names the door too), else asks once as it starts listening
  (`main_take_arrival`, like `main_take_pending`), and on its first three arrivals says the film
  waits, with "Back to the film ⌘2" (`open_window('player')`). An older Player sends neither and
  nothing is said. The Player's own changes of that release (lines that never move with the bars,
  practice modes that turn off on a second press, the app's language faces with a font per
  language) are all in the bundled web app; all its faces ship in `web/`, so they draw offline.
- **Every way into the Player is a door** (`player_window::Door`, spec
  `uiux/2026-10-31-player-next/spec.md` A1, for the activity reports): `start` (the retired
  Start window's Open a video…, kept in the shared list), `launch` (the launch table, the Dock, a second launch, `--player`),
  `tray` (the panel's Watch row, the tray menu's Open a video…), `watch`, `today_card`,
  `first_five` (the learning window's Player page and Today's cards), `popup_hint` (the card's
  video hint), `drop` (a file dropped on the learning window), `file` (Open
  with, a file association, the arguments, the bundled clip), `menu` (⌘O, Window → Film, Ctrl+2). The core
  says it in the route (`door=<door>`) when it makes the window, or as `player:door` when it
  brings the window forward from behind; a Player already in front hears nothing. The page
  sends it on (`player.window {from}`). `open_player`'s `from` takes only the learning window's
  own doors (`watch`, `today_card`, `first_five`, `menu`); the list is kept the same as the
  page's and the server's allow-list.
- **The panel's Player row** (spec A2): "Watch a video…" with ⌘O / Ctrl+O above the phone row,
  signed in and out, or "Continue {title} · {n} min left" (the newest Continue watching entry
  still where it was and not finished; under a minute left, no minutes). It calls
  `panel_watch` (door `tray`). The panel may read `media_recent` for it, nothing else of the engine.
- **The card's video hint** (spec A5): when the app in front is a video player (`video_hint.rs`:
  the names macOS and Windows report, compared without case), the card says "Watching in
  {App}? Open the film in Lexpad Player and click any word." with Open… (`open_player_pick`,
  door `popup_hint`). The core decides and records in one step (`video_hint` command): once
  per app every 14 days, 3 times in all on this computer (`settings.json` `videoHint`), never
  signed out.
- **Which window a launch opens is one table** (`launch::first_window`, Player spec
  `uiux/2026-11-08-player/spec.md` B1, owner QB1 and QB4 8 Nov 2026, a test per row): a video
  that opened Lexpad is the only window (B; decided `FIRST_WINDOW_GRACE` after
  `RunEvent::Ready`, because macOS hands the file over as `RunEvent::Opened` after `setup`);
  started by the login item (`--login`, the autostart's argument; the Store's StartupTask
  activation) nothing, or Lexpad's window at Home when Settings asks for it (F); `--player` (the
  Start menu's "Lexpad Player", a pinned Player button) Lexpad's window on its Player tab (G);
  otherwise Lexpad's window on its Player tab (`/watch`), signed in or out (A, C, D, E; signed out
  it shows its own signed-out screen), unless a signed-in learner chose Today under Settings →
  This computer → "When I open Lexpad" (`open_at`), which means Home (`/`) now. The Player tab
  opens in Lexpad's own window even for a learner who prefers the browser (it plays this
  computer's files); Home follows that preference. The Dock and a second launch ask the same table
  (`open_again`). The Settings window never opens by itself, nor the film window.
- **"When I open Lexpad" tells a choice from the default** (`open_at_set`, written only by
  `set_open_at`). A settings file from 0.3.29 or older always held `openAt`, so only a value
  other than its old default `leftOff` can have been chosen: `settings::migrate` keeps `today`
  and `player` as chosen, and turns a missing or `leftOff` value into the Player with
  `player_home_note`, the one-time "Lexpad now opens on the Player. Prefer Today?" note, shown
  on the Player tab since 5 Dec 2026 (`player_home` says it is due, `player_home_note_seen` ends
  it; both names kept). The words stay `today` / `player`: old files read as before. Tested on
  saved files in `fixtures/settings`.
- **The bundled one-minute clip** (`clip.rs`, owner QB2; shown on Player home until 5 Dec 2026):
  one minute of Tears of Steel (CC BY 3.0; the credit is in `clip/CREDITS.txt`, on the page and in
  About, "Tears of Steel (CC BY 3.0), Blender Foundation | mango.blender.org.", which also covers
  the Player tab's 2.4 s demo; the demo and its stills ship in the bundled web build, `web/player/`,
  played from `'self'`/`blob:`, which the CSP allows) with the film's official
  subtitles in 20 languages, shipped in the resources (`bundle.resources`; the MSIX copies
  `clip/` beside the exe). `player_home` lists the languages; the page picks the learner's
  (system language, then time zone, else French) and `player_open_clip` stages the film in the
  app's data folder with exactly English and that translation beside it, so the Player shows two
  tracks, and opens it like any file (door `file`).
- **One Dock tile on macOS** for both windows (`docs/player-dock-icon.md`). Windows gives the
  Player its own taskbar button (AppUserModelID `Lexpad.Player`, `taskbar::own_button`).
- **The menu bar mirrors the Player's keys** (File → Open Video… ⌘O, Playback, Subtitles) with
  no bare-key accelerators: a menu item with a plain key would be taken from every text field.
  The Window menu is Lexpad ⌘1 and Film ⌘2; Playback, Subtitles and Film are greyed while no film
  is open (`app_menu::film_menus`, set as the film window opens and closes; tested), so with no
  film ⌘2 reaches the page, whose own key asks `open_window('player')`: the Player tab. ⌘O with no
  film shows the core's Open panel. "Home ⇧⌘H" is gone with Player home.
  Each item sends its command to the Player (`player:menu`); the page owns the keys. Playback's
  line tools (Type What You Hear, Type Every Line, Shadowing, Shadow Every Line) have no
  accelerator at all: ⌥T / ⌥S would take "†" / "ß" from every text field. The page keeps the two
  check marks and the Say rows true with `player_menu_state`
  (`{typeEvery, sayEvery, say: "shown"|"hidden"}`); before it calls, and after the Player
  closes, the checks are off and the Say rows are not in the menu. On Windows the command does nothing.
- **Shadowing's microphone** (once Say it back; `line_tools::page_permission`): the Player window answers its
  webview's microphone request with Allow (WKUIDelegate on macOS, WebView2 `PermissionRequested`
  on Windows), so only the system's own prompts and settings decide; every other kind is left to
  the webview's default. Both Mac builds carry the usage strings and the audio-input entitlement.
- **The Player's right-click menu is the system's** (`player_context_menu`): the page names the
  items and their keys (from its own key table), the core checks them (`check_context_menu`: two
  levels, `CTX_MAX_ITEMS`, short labels, commands of the form `name[:arg]`) and pops the native
  menu at the pointer (or, opened from the keyboard, at the `position` the page names); a choice
  goes back as `player:menu` (ids `ctx:<command>`). The same items
  on macOS and Windows. A key shown there is only drawn: a menu that is not in the menu bar
  takes no keys once it closes.
- **Windows 11 draws no border round the Player** (`taskbar::no_border`, `DWMWA_BORDER_COLOR`
  none): its accent border was a faint blue line at the foot of the black window. The shadow
  and the rounded corners stay.
- **No Start window** (retired 8 Nov 2026, owner QB4): the first launch was Player home (Lexpad's
  Player tab since 5 Dec 2026), whose first-run card said what the Start window said ("Watch. Click a word. Keep it.", Open a
  video…, Continue with Google / Apple, the film's CC BY 3.0 credit) and works signed out. What
  the learner does still sets `focus` (`launch::focus_after_video`); `learn` and `both` written
  by the Start window are kept. One sign-in wording everywhere: "Sign in…", "Not signed in",
  "Opens your browser. Lexpad never sees your password."
- **Every sign-in reaches a notebook** (admin audit, 9 Nov 2026: a third of the desktop sign-ups
  ended with none). The web app's first run (two languages and a first word) is the only place a
  notebook is made. Signed in from the film window (where most sign-ins started under Player home), the
  card, the panel or the small Settings window with an account that has no notebook, `connect`
  opens Lexpad's window on that first run (`launch::opens_setup_after_sign_in`), and so does a Mac
  sign-in finished after a restart (`resume_sign_in`, caller `launch::RESUMED`); the card, the panel and Settings say "Your notebook is not
  set up yet" with **Set up my notebook** (`open_web`), never a bare "Create a notebook in Lexpad
  first." Only when the API listed the notebooks on that read (`state` → `notebooksKnown`): an
  empty copy kept from before (offline, a cold start, a server error) says nothing, and the card
  says the notebooks could not be read instead. Lexpad's own window goes there anyway.
- **Nothing in the background unasked**: start on login is off on a new install (no "Background
  Items Added" on the first run); an install that had it keeps it, and it is re-applied with
  `--login` at each start. The first time the last window closes, once per install
  (`tray_hint_shown`), the panel hangs from the menu-bar icon with "Lexpad is still here"
  (`panel::show_hint`, 8 s or Got it) on macOS, or one toast says where the icon is on Windows.
- **"Lexpad Player" in the Windows Start menu**: the installer's second shortcut, the same exe
  with `--player` and the Player's AppUserModelID (`windows/media-open-with.nsh`; the MSI by the
  WiX fragment `windows/player-shortcut.wxs`). Not in the Store's MSIX: the Store refuses a
  package with more than one app entry (WACK "Application count", 27 Oct 2026), so it has one,
  and `scripts/msix-smoke.ps1` requires exactly one.
- **Capabilities.** `player.json` grants the Player the engine, the words queue, the card's
  calls, the API proxy and its own window's controls; `main.json` keeps of the engine only what
  the Player tab and Settings → Video player read, plus `media_relink` (its "Find the file…").
- **Engine requests** go in `NOTES-player-ui.md`, never as edits to `src-tauri/src/media/`.

## Back, visibility, starting the voice and drops (next release, uiux 2026-11-29-desktop-next)

What each webview gives the page by itself, and what the core adds. The page (lexpad_front) owns
every key and button; the core forwards nothing it does not have to.

- **Back closes the top overlay** (§3.6). Mouse back button, ⌘[ (Mac) and Alt+← (Windows) all
  reach the DOM; the core sends no event for them.
  - macOS, WKWebView: the mouse's back and forward buttons arrive as `pointerdown`/`mousedown`/
    `pointerup`/`mouseup`/`auxclick` with `button` 3 and 4 (middle is 1); ⌘[ arrives as
    `keydown` `{metaKey, key: "[", code: "BracketLeft"}`; ⌥← as `{altKey, key: "ArrowLeft"}`.
    No menu item holds ⌘[ (app_menu.rs: the only accelerators are ⌘O, ⌘,, ⌘1, ⌘2 and the
    system's), WKWebView does no back navigation of its own (`allowsBackForwardNavigationGestures`
    is off), so nothing else happens. Probed headlessly on macOS 26 (29 Nov 2026) with a
    WKWebView in a window never shown on screen and synthesised NSEvents. Many mouse drivers
    on the Mac send ⌘[ for the back button instead of button 3; both are covered.
  - Windows, WebView2 (Chromium): button 3 arrives the same way, and Alt+← as `keydown`. Chromium
    also navigates back on its own unless the page calls `preventDefault()` on the `mouseup` of
    button 3 and on the Alt+← `keydown`; the page must do that whenever it handled them (always
    in the Player). Not checked on a Windows machine yet (docs/windows-manual-test.md 25).
  - `lexpad:nav-back` (no payload) is the name kept for a core-forwarded back, should a future
    menu item or webview ever take one of these inputs; this build never sends it.
- **Is the window on screen** (§3.3, `window_visible.rs`). macOS: `document.visibilityState` is
  `hidden` when the window is minimised, hidden, on another Space or fully covered (WebKit
  follows the window's occlusion; probed: a window ordered in off screen reads `hidden`); the
  core sends nothing. Windows: wry never tells WebView2 the window was minimised, so the core
  sends `lexpad:window-visible {visible: false}` to that window (Lexpad's or the Player) when it
  is minimised and `{visible: true}` when it comes back (read on each `Resized` / `Focused`;
  only changes are sent; a new window starts visible and hears nothing). Covering by another
  window is not reported on Windows. The page counts only while `visibilityState` is `visible`
  and the last `lexpad:window-visible` (if any) said `true`; the 2.3.1 start hold's "leaving"
  should listen to it too, since its `onLeave` reads only `visibilitychange`.
- **Media may start without a click** in every window (§1.3 Resume opens the episode in Lexpad's
  window from a click in the Player): wry's default `autoplay: true` sets WKWebView's
  `mediaTypesRequiringUserActionForPlayback` to none and WebView2's
  `--autoplay-policy=no-user-gesture-required`. No config is needed and none is set; it holds
  only while no window passes `additional_browser_args` (they replace wry's arguments, and all
  of the app's WebView2s share one environment), which
  `main_window::tests::no_window_replaces_the_webviews_browser_arguments` checks. Safe because
  the windows show only the app's own bundled pages (`is_app_page`). Probed on macOS 26: `play()`
  with no gesture resolves in a WKWebView.
- **Closing Lexpad's window** destroys its page, so a podcast playing there stops with it, held or
  not (the audio lives in that window). As for the Player, a page that registers
  `onCloseRequested` now holds the close and ends it with `destroy()` (`core:window:allow-destroy`
  in main.json) after saving where the episode was and letting the voice fade;
  `main_window::close_requested` closes the window itself on a second request or
  `CLOSE_FALLBACK` (2 s) after the first. A page that does not listen closes at once, as before.
- **A file dropped on Lexpad's window** that is not a video or a subtitle (those still open the
  Player): Tauri takes every drop, so the page's own `drop` event never carries the file. When
  exactly one file was dropped, the core keeps its path and sends the page
  `lexpad:file-dropped {id, name, size}` (never the path); the page asks for the bytes once with
  `main_take_drop(id)` (binary answer; refused over `DROP_READ_MAX`, a memory guard only: the
  page applies GET /config `importMaxBytes` to `size` first). For First words' Kindle step
  (§3.8): `vocab.db` or `My Clippings.txt`. Tauri's `tauri://drag-enter` / `drag-over` /
  `drag-leave` events tell the page when to show its drop state.
- **The checkout link** (§4): the page calls `open_in_browser("/pro/checkout?t=<token>")`;
  `app_path` keeps the query as given (tested with a 66-character URL-safe token). The core has
  no logger and no crash reporter, and `open_in_browser` writes nothing about the address, so
  the token is not recorded by the core.

## The Mac App Store build (2026-11)

Owner, 1 Nov 2026: every desktop release ships four builds; the fourth is the Mac App Store
copy (docs/mac-app-store-plan.md). One codebase: `--features mas` plus
`src-tauri/tauri.mas.conf.json`; every difference is behind `config::MAS` in the core and
`isMacAppStore()` in lexpad_front (`__LEXPAD_CONFIG.distribution === "mas"`).

- **Universal Purchase**: the copy is the macOS platform of the iPhone app's App Store record,
  bundle id `app.lexpad.ios`, the same subscriptions; the API needs no receipt change. The
  User-Agent says `(macOS; appstore)`, which the API sells through Apple (`selling.ios`).
- **Sandboxed**: the entitlements in `src-tauri/mas/` (each has its reason); FFmpeg and FFprobe
  are signed with `app-sandbox` + `inherit` only. Films come from the learner (chosen, dropped,
  opened); a same-name subtitle beside a film is a related item (`Info.mas.plist`,
  `Related.swift`, `media/files.rs`). Never add an entitlement without its reason in the file
  and the plan.
- **⌘⇧L is the Services key** (`NSKeyEquivalent`), not a global shortcut; no Accessibility, no
  ⌘C. `set_shortcut` keeps the key; `desktop_settings` says `shortcutVia: services`. On a first
  launch after an install macOS may not list the new service yet (TestFlight 0.3.27 needed a
  relaunch): the core probes its own service (`NSPerformService` with a one-run token, never a
  card) and rebuilds the list (`NSUpdateDynamicServices`) until it answers (`services_live.rs`);
  the panel says "Getting ⌘⇧L ready…" until then, and names the dmg's copy when it runs and
  takes the key. `scripts/mas-firstrun-test.sh` checks it on a fresh install.
- **Apple's in-app purchase only** (`appstore.rs`, `store_*` commands, granted to Lexpad's window).
  Nothing in the core decides a purchase; the window verifies with the API and finishes after 200. In the dmg and on Windows every `store_*` answers `unavailable`. `store_products`
  answers what the web app asks for (the plans and `pro_yearly_welcome`; an id StoreKit does not
  return is absent) with `isEligibleForIntroOffer` on each product, StoreKit's answer for this
  Apple ID in the product's group: the web app shows an Apple offer price only on the path Apple
  will apply, and none without the field (welcome offer contract §1a).
- **Signing in never leaves the app** (App Review Guideline 4, rejection of 0.3.33 on 19 Nov
  2026: "the user is taken to the default web browser to sign in"). `connect` here
  (`signin_mas.rs`, `SignIn.swift`): Apple → Apple's own Sign in with Apple sheet
  (`ASAuthorizationAppleIDProvider`, nonce whose SHA-256 Apple signs in), then `POST /auth/apple`
  from the core with device platform `desktop` (delegated by platform, `Principal.IsDelegated`);
  any refusal there (no Apple ID, an account in its deletion grace) goes on to the connect page.
  Google, e-mail and that fallback: the same connect page (PKCE, state,
  `lexpad://auth/callback`) in `ASWebAuthenticationSession`'s sheet over the window that asked,
  with the browser's cookies (not ephemeral); the sheet catches the callback itself
  (`auth::answer_from_callback`). Cancel, a newer sign-in and `CONNECT_TIMEOUT` end the sheet.
  The entitlement `com.apple.developer.applesignin` comes from the profile (the local test copy
  drops it, so its Apple button uses the sheet). The small windows (`signInVia: app`,
  `src/lib/signIn.ts`) and the web app (`signInWords.ts`) never speak of a browser tab here.
  Account deletion is in the window: Settings → Account → Delete account (`DELETE /me`).
- **No update line** (`latest_release` answers `install: appstore`, no versions), start on login
  through `SMAppService`, no private API (the panel's corners are a layer mask).
- **The dmg is untouched.** `scripts/release-mas.sh` restores Cargo.toml and Cargo.lock after the
  tauri CLI drops `macos-private-api` for the mas build. `pnpm check` builds the default
  features; before a Mac App Store release also run `cargo clippy --features mas --all-targets`,
  `cargo test --features mas` and `scripts/mas-storekit-test.sh`.
- No certificate, profile, key or key id is committed; they live in
  `~/Library/Keychains/lexpad-signing.keychain-db` and `~/.appstoreconnect/`.

## Hard rules

- **The core is the only part that touches tokens or the API.** The windows call commands and
  render answers; a command never returns a token. A new capability is a new command in
  `commands.rs`, listed in `build.rs` and granted in the window's capability file; nothing else
  is callable. No `fetch` from a window to the network: the CSP's `connect-src` is IPC, the
  local `lexmedia` scheme (the video player's media, served by the core) and `'self'` only.
  `'self'` is the app's own bundled files (`tauri://localhost`, `http://tauri.localhost` on
  Windows), never the network: the Reader's PDF engine (pdf.js, lexpad_front
  `features/reader/engine/pdf.ts`) reads `web/pdfjs/` (character maps for PDFs whose fonts are
  not inside them, Japanese and Chinese above all; the standard fonts) with `fetch` (13 Dec 2026,
  DK3; without it a CJK PDF drew no text). `script-src` stays `'self'` alone: the engine runs its
  plain JavaScript decoders (`useWasm: false`, no `.wasm` in the build), so no `'wasm-unsafe-eval'`.
- **Pictures and films on the asset domain may be shown, never fetched** (4 Nov 2026, Settings →
  Guides and Today box videos, uiux/2026-11-04-settings-guides §D8). `img-src` and `media-src` allow
  `https://assets.lexpad.app` (posters, list pictures, guide films; plain `<img>`/`<video>` loads,
  no credentials); `connect-src` does not, so a window still cannot `fetch` the network.
  **Podcasts (27 Nov 2026, owner: every feature in the desktop app)** add the API's origin
  `https://api.lexpad.app` to `img-src` and `media-src` only: the episode plays from the server's
  audio proxy (a token in the address, no credentials) and show artwork may be stored on the API
  (`/assets/<sha256>`). The web app draws a show's picture only from its own hosts (lexpad_front
  `features/podcasts/data/artwork.ts`), so `scripts/build-web.sh` builds it with the asset domain
  (`assets_origin`, `VITE_OFFER_ASSETS_ORIGIN`, as the phone shells' web.env) and refuses a `web/` without it:
  up to 0.4.0 it was left out and every show drew its Studio cover (DPOD, 13 Dec 2026;
  `main_window::tests::a_podcast_picture_from_our_asset_store_may_be_shown`, `src/webBundle.test.ts`).
  A publisher's address is never allowed; the web app plays only the proxy here
  (lexpad_front `features/podcasts/engine/hostSource.ts`), and the live transcript's own reads of the
  audio go through `api_fetch` (above). Lexpad's window answers the microphone like the Player's
  (`line_tools::page_permission`) for Shadowing in Now Playing. A local stack build plays podcasts
  only after its API origin is added to those two lists. `main_window::tests::
the_content_policy_shows_media_from_our_hosts_and_fetches_only_our_own_files` holds the policy. One
  `tauri.conf.json` CSP serves all four builds (dmg, Windows exe, MS Store msix, Mac App Store: the
  MAS config does not override `security`). The server's `guides` flag gets `minVersion.desktop`
  only once this build is live in all four stores.
- **The app never sees a password.** Signing in is RFC 8252: the system browser, a loopback
  redirect on `127.0.0.1:<random port>/callback`, PKCE S256 and a random state (`auth.rs`). The
  web app's `/connect-desktop` asks the API for a one-time code bound to the challenge and the
  address (`POST /me/desktop-codes`) and redirects; the app checks the state in constant time and
  trades code + verifier at `POST /auth/desktop/token` for a delegated session of platform
  `desktop`. **On macOS both copies (the site's dmg and the Mac App Store copy) ask for
  `lexpad://auth/callback`** (RFC 8252 §7.1; owner 9 Nov 2026; the Mac App Store copy may not
  listen on a port, App Review 2.4.5(i), and has no `network.server`). The scheme is in
  `Info.plist` and `Info.mas.plist` (each with its own URL name); macOS opens the URL in the
  running app, or starts it; `tauri-plugin-deep-link` hands it to `auth::SchemeWait`, which takes
  only that exact callback with the waiting state, once. The state and verifier are also kept in
  the Keychain (`store::PendingKeyring`) until answered, cancelled or `CONNECT_TIMEOUT`, so a
  Lexpad quit meanwhile finishes the sign-in when macOS starts it for the link
  (`commands::resume_sign_in`). With both copies installed macOS gives the link to one of them;
  one that is not waiting passes it to the other if that one runs (`signin_macos::to_other_copy`,
  once, marked `fwd=1`). A run whose bundle does not register the scheme (development, the
  player test build) uses the loopback, as Windows always does. The API takes the address only
  because it is in `DESKTOP_APP_REDIRECT_URIS`, and the web app only that exact string. That session cannot connect other clients, change the password or allow an
  assistant, is listed under Signed-in devices as "Desktop app", and is revoked on sign-out.
- **Tokens live in the operating system's credential store**, one entry per API origin (so a
  development build never touches the production session): the refresh token and who it
  belongs to. The access token is memory only. Refresh is single-flight (the session mutex in
  `api.rs`); a refused refresh forgets the session. The server replaces the refresh token as it
  answers and ends the session when the old one comes back, so the new one must not be lost: the
  refresh runs in its own task (a caller that stops waiting does not cancel it), a write the store
  will not take (`StoreError::Unavailable`, a locked Keychain) is held in memory and tried again
  until it lands or the session is signed out, quitting waits for both (`Api::close`, at most
  `EXIT_WAIT`), and a store that cannot be read yet is an error, never "signed out". A no to the
  Keychain's question (`Refused`) is final: it is not asked again.
- **Where a word came from, for the activity reports** (reports/specs/2026-10-26-activity-tracking.md
  in the workspace): the core's own lookup and add send `X-Lexpad-Surface` from the capture that
  opened the popup (`commands::surface_of`: the shortcut, the selection or a word typed after it,
  is `desktop.shortcut`; the Services menu `desktop.services`; the tray panel's box `desktop.tray`;
  a word the video player saves through `words_save` (sent now or from the queue), or looks up and
  adds through `lookup` / `add_word`, `desktop.player` or `desktop.player.transcript`, from its
  `from`, which wins over the popup's capture and refuses any other value),
  and only while GET /config says `activity: true` (`Api::activity_now`: the cached answer only,
  never awaited on a word's path; refreshed in the background at start, after sign-in and when 6
  hours old, one read at a time; never heard is off, and a failed read keeps the last answer heard). The window's app sets its own (`desktop.app.*`) and the
  proxy lets them through. Background calls (the inbox poll, settings) say nothing.
- **Every call says which copy it is, in its User-Agent and nothing else** (`config::user_agent`,
  since 0.3.11): `Lexpad-Desktop/<version> (macOS)`, `(Windows; store)` for the Microsoft
  Store's MSIX (`msix::is_packaged`) or `(Windows; direct)` for the installer from lexpad.app,
  and `(macOS; appstore)` for the Mac App Store copy.
  The API keeps it with the session the sign-in opens, so the operator console can show
  "Desktop app · Windows · Store". No machine name, account or other detail goes in it.
- **The selection is read only when the shortcut is pressed, and only the selection.**
  Accessibility first (macOS `AXSelectedText`, Windows UIA TextPattern), then the clipboard:
  save every item and type, send ⌘C / Ctrl+C after the shortcut's own modifiers are released,
  read, put back exactly; if nothing was copied the clipboard was never touched. A password
  field is never read. The text around the selection is used only to find the one sentence the
  word was in; nothing else of it leaves the device.
- **"Seen in <App name>", never a window title.** The private note is the app's display name
  ("Seen in Microsoft Word"): window titles carry document names, e-mail subjects and the people
  in a chat, and the note reaches exports and shared notebooks. `seenIn` strips control
  characters and keeps it short. The sentence is kept as the first example only when the
  accessibility interface gave the text around it; the clipboard path gives no sentence, and
  nothing is ever made up to fill one.
- **The card's AI-written meaning can be reported** (store rules for generative AI, Microsoft
  Store 11.16, 2026-10-13). Once meanings arrive the card shows a quiet Report; it calls
  `open_report` with base64url of the card's text (`src/lib/report.ts`, the extension's same
  payload), and the core checks it is base64url only and opens the web app's
  `/report-ai#r=…` in Lexpad's window or the browser (as `open_web` decides), where the form is.
- **The card is the extension's card.** Same copy, same states (looking up, meanings, "already in
  your notebook", offline, "not available right now" with no reason or number), same routing by
  script (`script.ts`), same `compose`. A change to the card's behaviour lands in both repos.
- **Learners bring their own words.** The app adds only what the learner selected or typed. AI
  enriches that word; nothing suggests words or fills a notebook.
- **Limits are enforced, never announced.**
- **Permissions stay minimal.** Capabilities grant the event listener and our own commands per
  window, nothing else: no shell, no fs, no http from the windows. The only addresses the app
  opens are on `APP_ORIGIN`: the connect page, the web app's home and a word's page
  (`/words/<id>`, the id checked as an API id), a checked same-origin path for Lexpad's window,
  and the system's Accessibility, Notifications, Microphone and Speech Recognition settings
  (the last two for the Player's Say it back, `player_open_privacy`, by a name the page sends,
  never an address), all built in Rust. A small window
  passes at most an id, never an address; Lexpad's window may hand the system browser an https
  or mailto link the learner clicked, nothing else. No remote
  code; the updater is off (TODO before 1.0).
- **Every window stays inside the work area** of its monitor: never under the menu bar, the Dock
  or a taskbar on any edge (`placement.rs`, from `Monitor::work_area`, which is
  `NSScreen.visibleFrame` / `GetMonitorInfoW` `rcWork`). A window taller than the work area is
  cut to it and its page scrolls; the card keeps its header and its buttons in view (sticky).
  Placement works in global points on macOS and physical pixels on Windows; never mix them.
  The card is dragged by its header (`data-tauri-drag-region="deep"`, the window's only
  `core:window` permission) and nothing about where it was is remembered.
- **No Dock icon while idle.** `LSUIElement` and the Accessory activation policy; only
  Lexpad's window and the Settings window bring a Dock icon while open (`refresh_dock`). The
  panel and the card never do.
- **Recently added words are this computer's own record** (`settings.json`, at most five, each
  tagged with the account): the panel lists them; signing out forgets that account's. Nothing is
  suggested and nothing is fetched to fill the list.
- **Development builds never register themselves to start at login** (`config::is_development_build`:
  debug, or built against a non-production API).

## Build and release

- `pnpm check` (prettier, tsc, vitest, vite build, rustfmt, clippy `-D warnings`, cargo test) is
  the pre-commit gate. Enable the hooks with `git config core.hooksPath .githooks`. The hook on
  this Mac is the only thing that compiles the macOS-only modules on every commit.
- CI is billed by the minute (private repository; macOS ×10, Windows ×2), so it is kept small:
  every push and pull request runs one Linux job (what `pnpm check` runs, on Linux with dead code
  allowed since capture and notifications are stubs there, then clippy for the Windows target); docs-only pushes run nothing. Only a `v*` tag or a manual run
  (`gh workflow run build`) builds on Windows: installers, a silent install and start, and the
  placement smoke test. Do not add a macOS job or a per-push Windows job back.
- The placement smoke test is `pnpm tauri build --no-bundle --features smoke-test`, then
  `lexpad-desktop --smoke-test`; it prints every rectangle and exits 1 if one leaves its work area.
  It does not touch the credential store, the shortcut or the login items, and runs beside an
  installed copy. The same build run with `--film-window-test [film]` checks that the film's window
  stays on the film when Lexpad's window is opened at a page or again (CI runs it on Windows). The
  core names the window (`emit_to`); the page must listen with its own window as the target, because
  Tauri's plain `listen` also hears what is sent to another window.
- **macOS release**: `scripts/release-mac.sh` on this Mac (universal `.dmg`, production, signed
  with the Developer ID and checked with `codesign`, notarized with `notarytool` and the App
  Store Connect API key from `~/.appstoreconnect/lexpad.env`, stapled, smoke-tested, SHA-256
  printed; the Mac must be awake and unlocked). Without the Developer ID certificate it says so
  and falls back to "Lexpad Local Signing", not notarized. The certificate's key is made by
  `scripts/make-developer-id-csr.sh` (README, "macOS signing"). The whole release flow (tag, Windows artifact from CI, the Mac
  `.dmg`, the landing's downloads) is in README, "Release steps".
- `pnpm app:dev` runs it against production; for a local stack build with
  `LEXPAD_API_ORIGIN=http://localhost:8091 LEXPAD_APP_ORIGIN=http://localhost:4173 pnpm tauri build --bundles app`
  (the API's CORS must allow the web app's origin).
- `scripts/e2e-local.sh` runs the end-to-end test against a local API and web app (see
  `docs/e2e/README.md`); it refuses anything but localhost. `scripts/e2e-main.sh` does the same
  for Lexpad's window: sign in through the browser, Today, practice online and offline, a word
  opened from the panel, sign out.
- After any change in `lexpad_front` that the window should carry: commit it there, run
  `scripts/build-web.sh <front checkout>` here and commit `web/` with the front commit in the
  message. The script refuses a dirty front.
- **`web/` holds no source map** (owner, 27 Oct 2026): this repository and its installers are
  public, and a map is the whole readable source of `lexpad_front`. The front's native build
  makes none; `build-web.sh` refuses a `web/` with a `.map` or a `sourceMappingURL`, and
  `src/webBundle.test.ts` (in `pnpm check` and CI) fails on one.
- Rust comes from the official rustup installer into the user's home (`~/.cargo`), no sudo.
- **Microsoft Store**: the tag's CI run also makes `Lexpad_<version>_x64.msix` (artifact
  `lexpad-desktop-msix`, unsigned; the Store signs it). Each release is a new Partner Center
  submission with that file (README, "Microsoft Store"). Anything that writes outside the app's
  own folders or the credential store must be checked inside the package: a packaged app's
  registry writes stay in the package (that is why start on login is `msix.rs` there).
- Releases: see README. macOS is signed with the Developer ID and notarized (Apple team
  6Z95MR26LZ), locally only: CI builds no macOS. Windows is unsigned until a certificate exists
  (TODO in `.github/workflows/build.yml`). No key, key id or issuer id is ever committed here:
  this repository is public.
- Bump `version` in `package.json` only; `tauri.conf.json` reads it. Keep `Cargo.toml` in step.
- **GitHub Release** (every release, owner 2026-10-09): after the Windows CI run and the Mac
  `.dmg`, `gh release create v<version> --verify-tag --latest` titled "Lexpad for Mac and Windows
  <version>" (no "(beta)": out of beta since 2026-10-21, owner), with `Lexpad_<version>_universal.dmg`, `Lexpad_<version>_x64-setup.exe`,
  `Lexpad_<version>_x64_en-US.msi` (the CI artifact's names) and a `SHA256SUMS.txt` of those three
  files. Its values must equal the landing's `site/downloads/lexpad-desktop.sha256`; download the
  release back and run `shasum -a 256 -c SHA256SUMS.txt`. Notes: what's new in plain English
  (from the landing changelog), the install notes as the download pages word them (Mac signed
  and notarized since 0.3.7, the Windows installers unsigned), links to lexpad.app/download/mac and /windows, the CI run id, then a "Technical"
  list with commit ids. This repository is public: no secrets, keys or private notes in a release.

## Git

Conventional Commits, small commits, no AI attribution in messages (the `.githooks/commit-msg`
hook rejects it). Remote over HTTPS only; commits and tags unsigned (`commit.gpgsign=false`,
`tag.gpgsign=false` locally). Pushing `main` deploys nothing; CI builds artifacts only for a tag.
