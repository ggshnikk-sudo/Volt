"""Regenerate the original Volt notification sounds.

The sounds are synthesized here from sine partials, short noise transients and a
tiny feedback-delay tail, so they ship with the project under its MIT/Apache-2.0
license and do not depend on any third-party sample library.

Usage:
    python assets/sounds/generate.py
"""

import math
import os
import random
import struct
import wave

RATE = 48000
OUT_DIR = os.path.dirname(os.path.abspath(__file__))


def env(t, attack, decay):
    if t < 0:
        return 0.0
    a = min(1.0, t / attack) if attack > 0 else 1.0
    return a * math.exp(-t * decay)


def bell(freq, t, decay=4.6, bright=1.0):
    if t < 0:
        return 0.0
    value = 0.0
    for mult, amp in (
        (1.0, 1.0),
        (2.01, 0.30 * bright),
        (3.02, 0.12 * bright),
        (4.97, 0.05 * bright),
    ):
        value += (
            amp
            * math.sin(2.0 * math.pi * freq * mult * t)
            * math.exp(-t * decay * (mult**0.6))
        )
    return value


def soft_wood(freq, t, decay=9.0):
    if t < 0:
        return 0.0
    body = math.sin(2.0 * math.pi * freq * t) * math.exp(-t * decay)
    body += 0.35 * math.sin(2.0 * math.pi * freq * 2.0 * t) * math.exp(-t * decay * 1.6)
    body += 0.18 * math.sin(2.0 * math.pi * freq * 3.0 * t) * math.exp(-t * decay * 2.2)
    return body


def reverb(left, right):
    taps = ((0.031, 0.30), (0.067, 0.18), (0.113, 0.10), (0.181, 0.06))
    out_l = [0.0] * len(left)
    out_r = [0.0] * len(right)
    for idx in range(len(left)):
        l = left[idx]
        r = right[idx]
        for delay, gain in taps:
            d = int(delay * RATE)
            if idx >= d:
                l += right[idx - d] * gain
                r += left[idx - d] * gain * 0.85
        out_l[idx] = l
        out_r[idx] = r
    return out_l, out_r


def finish(left, right, peak_target=0.42):
    peak = max(max(abs(x) for x in left), max(abs(x) for x in right), 1e-9)
    scale = peak_target / peak
    frames = bytearray()
    for l, r in zip(left, right):
        l = max(-1.0, min(1.0, l * scale))
        r = max(-1.0, min(1.0, r * scale))
        frames += struct.pack("<hh", int(l * 32767), int(r * 32767))
    return frames


def write(name, left, right):
    path = os.path.join(OUT_DIR, name)
    with wave.open(path, "wb") as f:
        f.setnchannels(2)
        f.setsampwidth(2)
        f.setframerate(RATE)
        f.writeframes(finish(left, right))
    print(path, os.path.getsize(path))


def make_success():
    duration = 1.35
    n = int(duration * RATE)
    left = [0.0] * n
    right = [0.0] * n
    notes = (
        (0.000, 1046.50, 0.62, -0.15),
        (0.085, 1318.51, 0.60, 0.05),
        (0.170, 1567.98, 0.50, 0.20),
    )
    for start, freq, gain, pan in notes:
        mono = []
        for i in range(n):
            t = i / RATE - start
            mono.append(
                (
                    bell(freq, t, 4.2, 1.0)
                    + 0.18 * bell(freq / 2.0, t, 3.0, 0.4)
                )
                * env(t, 0.004, 0.0)
            )
        l_gain = gain * (1.0 - max(0.0, pan))
        r_gain = gain * (1.0 + min(0.0, pan))
        for i, sample in enumerate(mono):
            left[i] += sample * l_gain
            right[i] += sample * r_gain
    for i in range(int(0.5 * RATE)):
        t = i / RATE
        shimmer = 0.035 * math.sin(2.0 * math.pi * 3136.0 * t) * math.exp(-t * 9.0)
        left[i] += shimmer * (1.0 + 0.2 * math.sin(2 * math.pi * 0.7 * t))
        right[i] += shimmer * (1.0 - 0.2 * math.sin(2 * math.pi * 0.7 * t))
    left, right = reverb(left, right)
    write("success.wav", left, right)


def make_error():
    duration = 0.72
    n = int(duration * RATE)
    left = [0.0] * n
    right = [0.0] * n
    rng = random.Random(7)
    for start, freq, gain, pan in ((0.000, 196.0, 0.8, -0.1), (0.145, 146.83, 0.9, 0.1)):
        mono = []
        for i in range(n):
            t = i / RATE - start
            value = soft_wood(freq, t, 7.5)
            if 0.0 <= t < 0.018:
                noise = rng.uniform(-1.0, 1.0) * math.exp(-t * 260.0)
                value += 0.22 * noise
            mono.append(value * env(t, 0.002, 0.0))
        l_gain = gain * (1.0 - max(0.0, pan))
        r_gain = gain * (1.0 + min(0.0, pan))
        for i, sample in enumerate(mono):
            left[i] += sample * l_gain
            right[i] += sample * r_gain
    left, right = reverb(left, right)
    write("error.wav", left, right)


if __name__ == "__main__":
    make_success()
    make_error()
