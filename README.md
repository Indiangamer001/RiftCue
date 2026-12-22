# RiftCue

**Control loud PUBG audio on Windows 11.** RiftCue runs in the system tray, watches the game’s audio level and reduces loud peaks. If you have a second, silent output, you can also bring out quieter movement sounds with Enhanced EQ.

## Download for Windows 11 x64

**[Download installer](https://github.com/Indiangamer001/RiftCue/releases/download/v3.4.0/RiftCue-3.4.0-setup.exe)** · **[Download portable ZIP](https://github.com/Indiangamer001/RiftCue/releases/download/v3.4.0/RiftCue-3.4.0-portable.zip)** · [SHA-256 checksums](https://github.com/Indiangamer001/RiftCue/releases/download/v3.4.0/RiftCue-3.4.0-SHA256.txt) · [Release notes](https://github.com/Indiangamer001/RiftCue/releases/tag/v3.4.0)

[RiftCue 3.4.0](https://github.com/Indiangamer001/RiftCue/releases/latest) is available for Windows 11 x64. Both Windows builds are unsigned. Close older copies first. Run the installer, or extract the entire portable ZIP to a writable folder and open `RiftCue.exe`. Start with a low headphone volume. Live-match validation is still pending.

![RiftCue panel in Glacier with Balanced selected, capture off and the headphone output visible](docs/panel.png)

*RiftCue in Glacier. The device shown is an example. Your own headphones appear under Headphones.*

## Choose your playback mode

| What you have | Mode | What changes |
|---|---|---|
| One headset or headphone output | Direct | RiftCue lowers the Windows game volume during loud passages. |
| Headphones plus a second, silent hardware output | Enhanced EQ | RiftCue plays a processed copy on your headphones. You can boost quieter sounds and reduce loud ones. |

```mermaid
flowchart TD
    A[Start PUBG] --> B{Have a silent second output?}
    B -->|No| C[Keep PUBG on headphones]
    C --> D[Direct volume control]
    B -->|Yes| E[Route only PUBG to the silent output]
    E --> F[Confirm the device in Enhanced EQ]
    F --> G[Hear processed sound on headphones]
    G --> H[Restore PUBG to headphones before quitting]
```

## Try it in a replay

1. Choose your headphones and press **Test L / R**. Turn Power on and start a replay.
2. Start with **Subtle**. Use **Balanced** for a stronger effect or **Aggressive** for the widest change. **Natural** is the lightest setting.
3. Compare the same few seconds at **0%** and **100% Strength**. Look for **Volume only** or **Footstep EQ** above the graph. Only the second mode can boost quiet sounds.
4. Try **Vehicle reduction** during a sustained engine sound. Voices and background noise can change too.

> [!IMPORTANT]
> In Enhanced EQ, 0% keeps forwarding original audio. Power Off stops capture. Restore PUBG to your headphones before stopping RiftCue or your game may go silent.

## Appearance

Use the theme dropdown next to the RiftCue logo. The seven new designs and Classic switch instantly. The selection is saved in config.json and leaves the sound profile and routing unchanged.

![Eight theme choices shown in the native Windows header](docs/themes.png)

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

The included workflow is designed to build a separate portable ZIP on a version tag. The release downloads above were built locally. Test in a real replay before distribution. The bundled installer and portable app are unsigned.

Independent project distributed under MIT. No affiliation with PUBG or third-party audio vendors.
