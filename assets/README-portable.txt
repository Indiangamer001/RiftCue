# RiftCue 3.4.0

Native Windows 11 x64 audio control for PUBG. Close older versions first. Install the setup EXE or extract the entire portable ZIP to a new writable folder and open RiftCue.exe. Start at a comfortable low listening level. No web server or browser is required.

## Appearance

Use the theme dropdown next to the RiftCue logo. The seven new designs and Classic switch instantly. The selection is saved in config.json and leaves the sound profile and routing unchanged.

## Direct playback

Keep PUBG on your physical headphones. This mode reduces loud events using the game's Windows session volume. It cannot apply frequency EQ. Select a physical jack manually if Windows reports it as speakers. Check Test L / R. Disable competing EQ, spatial effects, virtual routing and monitoring for PUBG. Keep your hardware drivers. RiftCue does not remove software or change Windows routing.

## Enhanced EQ

1. Keep your headphones selected in RiftCue and turn Power on. Start PUBG with audio playing.
2. In PUBG mixer, route only PUBG (sometimes D3DProxyWindow) to a separate, silent HDMI or DisplayPort display or unused physical speaker jack. Keep the game unmuted. Never use an audible second output. If none is available, use Direct.
3. Click Enhanced EQ and confirm the named silent device. The app checks the active game session. Check for Enhanced sound and Footstep EQ. Approval is temporary and may need renewal after a route change, game restart or interruption.
4. Compare the same replay at Strength 0% and 100%. At zero, Enhanced mode continues to capture and forward original game audio. Direct mode stops measuring at zero. Start with Subtle. Aggressive can raise quiet sounds considerably, including voices or noise in the same bands.
5. Return PUBG to your headphones in Windows before Power Off, Quit or uninstalling. Power Off stops capture and forwarding. Without a direct route the game can go silent. Closing the panel hides it in the tray.

## Privacy and limits

RiftCue identifies TslGame.exe by process name and uses Windows application loopback for its process tree. This includes any mixed-in chat. It does not record files, use the microphone or transmit audio. Its local setup scan checks installed applications, processes and endpoints. Names alone cannot establish program identity or prove that a particular effect is active. Device changes are checked periodically. In-game voices and individual players cannot be isolated.

Settings are in config.json next to the portable executable or under %APPDATA%/RiftCue. Keep personal settings and local build folders out of source control. After a forced shutdown check the game's volume and route.

## Build and test

Use a fresh Windows checkout with Rust GNU x64, Python 3 and Inno Setup 6. Run cargo test --release --locked then .\build.ps1. Hardware, panel and timing tests are opt-in with cargo test --release --locked -- --include-ignored --test-threads=1. Run on a test PC with headphones and PUBG closed. Use cargo test --release --locked compare_profiles -- --nocapture for synthetic gain checks.

The GitHub workflow builds on a version tag and stages a portable ZIP with provenance. It does not publish a release. Test in a real replay before distribution. The bundled installer and portable app are unsigned.

Independent project distributed under MIT. No affiliation with PUBG or third-party audio vendors.
