# bboxy450-singularity-mobile

A phone app for bboxy450-singularity on your Mac. Most work stays on the Mac; the
phone watches and steers.

- **Swarms and seats.** Every swarm with its seats and their live state: working,
  asks you, needs approval, failed, idle.
- **Harness output.** Tap a bboxy harness seat to open its output: the transcript,
  status, approvals and composer, drawn by bboxy450-harness's own view (the code the
  Mac pane runs), over a pipe to the seat's socket. Swipe left or right to step
  between harness seats.
- **Task documents on iPhone.** Tap a row under Tasks to read its Markdown.
  WASM links and embeds draw inside the document, using the paired Mac and the
  revision named in the link. Touch the running artifact to interact. A
  hardware keyboard can send game keys after you tap it. Done returns to Tasks.
  The paired Mac must support the phone door’s `task_document` request.
  The selected swarm also shows assigned tasks below their seats. Tap a row to
  open the same document.
- **WASM replies on iPhone.** A cartridge in an assistant reply runs in the
  transcript. Tap its frame to give it keyboard focus. In a reply or task
  document, tap the corner arrows to enter or leave fullscreen. The arrows fade
  after a moment. Tap the game to reveal them. VoiceOver and Switch Control keep
  the button visible. Leaving fullscreen returns to the
  same spot with the game still running.
- **Other seats** get a message box; the text goes to the seat as your message.
- **Paste on iPhone.** Tap a draft to focus it. Touch and hold the input, then tap
  **Paste**, or use **Command-V** on a hardware keyboard. Pasted text stays in the
  draft until you send it.
- **Voice.** `Mic` dictates into the draft, recognised on the phone when it can be.
- **Attachments.** `+` adds photos and screenshots (sent as images) and files (put on
  the Mac under `run/phone/files`; the draft gets the path).
- **Light and dark** follow the system.

The app dials the Mac's phone door over Tailscale (bboxy450-singularity
`crates/bbt-mux/src/phone_door.rs`, port 47450). To pair it, create
`~/Library/Application Support/bboxy450-term/run/phone/token` (64 hex
characters, mode 0600), restart bboxy450-singularity, and open the link written to
`run/phone/pair-url` on the phone, for example by scanning it as a QR code with
the Camera. Until it is paired, the app shows one line saying so. It draws the same Rust UI kit as
[bboxy450-singularity](https://github.com/bboxy450/bboxy450-singularity), pinned under
`vendor/bboxy450-term`.

Start on an Apple silicon Mac with Xcode and an iOS simulator runtime from iOS 17 through 26,
Homebrew, Rustup, Python 3.11 or newer, and cargo-nextest. Initialize a fresh checkout
with `git submodule update --init`, then
`git -C vendor/bboxy450-term submodule update --init crates/bboxy450-harness` (the seat
screen runs the harness that term pins).

## `make help`

Lists the build, verification and pin commands below.

## `make test`

Runs nextest and renders the portrait Inbox through the UI kit's headless GPU
device to `target/smoke/host.png`. The test measures the fixture question in the
draw list and compares the rendered frame to a frame with that question removed.

## `make test-formal`

Exports a bounded TLA+ model of one Inbox row and its foreground surface
through Yarn. It compares all reachable states and action-labeled transitions
against pinned Java TLC. The model assumes a redraw eventually runs while the
app stays foregrounded. The broken control retains the surface on suspend and
must violate the surface invariant. The coverage inventory lists behavior checked
through the implementation. Results and source hashes are in
`target/formal/evidence.json`. This gate also runs under `make test`.

## `make test-licenses`

Checks source notice headers and the shared license and bundled-font notice.
This gate also runs under `make test`.

## `make ios-sim`

Builds the Rust static library for `aarch64-apple-ios-sim` and links it with
Clang into `apps/ios/bboxy450-singularity-mobile.app`. The bundle uses an Info.plist
and an Objective-C entry point, `apps/ios/main.m`, whose scene delegate gives winit's
window to the UIScene that iOS 27 requires. It needs no Xcode project or Apple account.
The smoke test uses the newest installed runtime.

## `make ios-smoke`

Creates or boots the dedicated `bboxy450-smoke` simulator, installs the app,
waits for its first-frame marker, and checks the captured Inbox pixels in
`target/smoke/ios.png`. The launch log is `target/smoke/ios.log`.

## `make testflight`

Builds the device app into an `.xcarchive` from a clean tree and uploads it once
to TestFlight. `make ios-ipa` exports a signed IPA without uploading it. The
procedure, credentials and upload record are in [docs/testflight.md](docs/testflight.md).

## `make android-tools`

Installs Homebrew's OpenJDK 17, Android command-line tools, platform-tools,
API 35, build tools, the NDK, emulator and an ARM64 Google APIs system image.
`ANDROID_HOME` defaults to `~/Android/Sdk`. The command checks disk space
before installing, accepts SDK licenses through stdin, installs cargo-ndk,
and prints the sizes of the SDK, image, emulator, NDK and JDK.

## `make android-apk`

Builds a Rust ARM64 `.so` with cargo-ndk and packages it as a NativeActivity
debug APK at `target/android/bboxy450-singularity-mobile.apk`. The build creates a
local throwaway APK signing key under `target/android`.

## `make android-smoke`

Boots the dedicated headless `bboxy450-smoke` AVD under `target/android/avd`,
installs the APK, waits for the first frame, and checks
`target/smoke/android.png`. It taps the first answer button, backgrounds
and resumes the app, and confirms the answer survives surface recreation in
`target/smoke/android-answered.png`. It terminates the emulator it started.

## `make bump-term [REV=sha]`

Moves the shared UI kit pin to its `origin/main`, or a specified commit on
that branch, refreshes the Cargo resolution, and stages the gitlink and lockfile.
