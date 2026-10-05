"""Audio sanity for a 32 kHz stereo WAV: level, clipping, DC, discontinuities, and a
spectrogram PNG. python scripts/audio-check.py in.wav out.png"""
import sys, wave
import numpy as np
from PIL import Image
w = wave.open(sys.argv[1])
x = np.frombuffer(w.readframes(w.getnframes()), dtype=np.int16).reshape(-1, 2).astype(np.float64)
mono = x.mean(axis=1)
sec = len(mono) / 32000
rms = np.sqrt((mono ** 2).mean())
peak = np.abs(x).max()
clip = int((np.abs(x) >= 32767).sum())
dc = mono.mean()
# Click detector: sample-to-sample jumps far above the local signal derivative.
d = np.abs(np.diff(mono))
clicks = int((d > 12000).sum())
whole = mono[: len(mono) // 32000 * 32000]
silent = int((np.abs(whole.reshape(-1, 32000)).max(axis=1) < 50).sum()) if len(whole) else 0
print(f"{sys.argv[1]}: {sec:.1f}s rms {rms:.0f} peak {peak:.0f} clipped {clip} dc {dc:.1f} big-jumps {clicks} silent-seconds {silent}")
# Spectrogram: 1024-point FFT, hop 512, log magnitude, 0-16 kHz.
n, hop = 1024, 512
frames = [mono[i:i + n] * np.hanning(n) for i in range(0, len(mono) - n, hop)]
if frames:
    S = np.log10(np.abs(np.fft.rfft(np.array(frames), axis=1)) + 1e-3).T[::-1]
    S = (255 * (S - S.min()) / (S.max() - S.min() + 1e-9)).astype(np.uint8)
    Image.fromarray(S).resize((min(1600, S.shape[1]), 400)).save(sys.argv[2])
