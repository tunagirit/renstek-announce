"""Hazır zil seslerini üretir (hepsi hesaplanır, kayıt ya da telifli ses yoktur): python3 src-tauri/sounds/uret.py
numpy ve ffmpeg gerekir."""
import pathlib, subprocess, wave
import numpy as np

SR = 44100
HERE = pathlib.Path(__file__).parent
rng = np.random.default_rng(7)


def t(sec):
    return np.arange(int(SR * sec)) / SR


def mix(length, notes):
    out = np.zeros(int(SR * length))
    for start, y in notes:
        i = int(SR * start)
        y = y[: len(out) - i]
        out[i : i + len(y)] += y
    return out


def struck(freq, sec, partials, attack=0.003):
    """Vurmalı ses: (oran, genlik, sönme süresi) bileşenlerinin toplamı"""
    x = t(sec)
    y = sum(a * np.exp(-x / d) * np.sin(2 * np.pi * freq * r * x) for r, a, d in partials)
    return y * np.minimum(1, x / attack)


CHIME = [(1, 1, 1.1), (2, 0.35, 0.7), (3, 0.18, 0.4), (4.2, 0.08, 0.2)]
BELL = [(0.5, 0.5, 3.0), (1, 1, 2.2), (1.19, 0.5, 1.6), (1.5, 0.35, 1.3), (2, 0.55, 1.1), (2.74, 0.25, 0.6), (4.07, 0.12, 0.3)]
GONG = [(1, 1, 3.2), (1.48, 0.7, 2.6), (2.09, 0.55, 2.0), (2.56, 0.4, 1.5), (3.43, 0.3, 1.0), (4.9, 0.15, 0.5)]


def okul_zili():
    """Çekiçli elektrikli zil: saniyede 22 vuruş"""
    hits = []
    for k in range(int(4.2 * 22)):
        f = 1450 * (1 + rng.normal(0, 0.001))
        hits.append((k / 22 + rng.uniform(0, 0.002), rng.uniform(0.85, 1) * struck(f, 0.7, [(1, 1, 0.16), (1.51, 0.6, 0.12), (2.32, 0.5, 0.08), (3.77, 0.3, 0.04)], 0.0006)))
    return mix(5.0, hits)


def melodi():
    """Dört notalı yükselen ve inen çan melodisi"""
    seq = [523.25, 659.25, 783.99, 1046.5, 783.99, 659.25, 523.25]
    return mix(6.0, [(0.42 * i, struck(f, 2.6, CHIME)) for i, f in enumerate(seq)])


def ding_dong():
    return mix(6.0, [(s, struck(f, 2.6, CHIME)) for s, f in [(0, 659.25), (0.8, 523.25), (2.6, 659.25), (3.4, 523.25)]])


def can():
    return mix(7.5, [(1.5 * i, struck(392, 4.5, BELL)) for i in range(3)])


def gong():
    """Anons öncesi üç tonlu gong"""
    return mix(6.0, [(s, struck(f, 4.0, GONG)) for s, f in [(0, 392.0), (0.75, 329.63), (1.5, 261.63)]])


SOUNDS = {"Okul zili": okul_zili, "Melodi": melodi, "Ding dong": ding_dong, "Çan": can, "Anons gongu": gong}
FILES = {"Okul zili": "okul-zili", "Melodi": "melodi", "Ding dong": "ding-dong", "Çan": "can", "Anons gongu": "anons-gongu"}

for name, make in SOUNDS.items():
    y = make()
    fade = int(SR * 0.4)
    y[-fade:] *= np.linspace(1, 0, fade)
    y = np.tanh(1.6 * y / np.abs(y).max()) / np.tanh(1.6) * 0.89  # benzer yükseklik, tepe -1 dB
    tmp = HERE / "gecici.wav"
    with wave.open(str(tmp), "wb") as w:
        w.setnchannels(1), w.setsampwidth(2), w.setframerate(SR)
        w.writeframes((y * 32767).astype("<i2").tobytes())
    out = HERE / (FILES[name] + ".mp3")
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-i", str(tmp), "-map_metadata", "-1", "-b:a", "96k", str(out)], check=True)
    tmp.unlink()
    print(out.name, f"{len(y)/SR:.1f} sn", out.stat().st_size, "bayt", f"rms {20*np.log10(np.sqrt((y**2).mean())):.1f} dB")
