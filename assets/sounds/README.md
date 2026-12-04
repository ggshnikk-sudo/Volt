# Volt sounds

These are original 48 kHz, 16-bit stereo WAV notification sounds synthesized by
`generate.py`. They contain no samples from Windows, GNOME or any other sound
theme, so they ship with Volt under the same MIT/Apache-2.0 license.

- `success.wav` — a soft rising three-note chime for successful commands and TUI actions.
- `error.wav` — a quiet low double tap for failures; deliberately not a buzzer.

Regenerate them with:

```sh
python assets/sounds/generate.py
```

At runtime Volt rescales the PCM samples to `sounds.volume` and caches the result
in `~/.voltconfig/sounds/`. Set `sounds.success_file` or `sounds.error_file` to use
your own WAV instead.
