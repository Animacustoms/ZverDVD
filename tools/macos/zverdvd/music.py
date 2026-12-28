#!/usr/bin/env python3
"""The launcher's song, in the manner of the 80s: 107 seconds, all of it computed here, from no one else's recording or tune,
and round without a seam. Needs numpy; only whoever builds the app runs it (build.sh), once.
Usage: python3 -I music.py out.wav"""
import sys, wave
import numpy as np
SR = 44100; BPM = 110; BARS = 49; SPB = 60 / BPM
N = int(round(BARS * 4 * SPB * SR)); rng = np.random.default_rng(1986)
NAMES = {'C':0,'C#':1,'D':2,'D#':3,'E':4,'F':5,'F#':6,'G':7,'G#':8,'A':9,'A#':10,'B':11}
def hz(n): return 440 * 2 ** ((NAMES[n[:-1]] + 12 * (int(n[-1]) + 1) - 69) / 12)
bus = {k: np.zeros((2, N)) for k in ('kick','drum','bass','pad','bell','lead','stab')}
def put(name, beat, x, gain=1.0, pan=0.0):
    """Lays a sound from this beat on; what goes past the end of the round is at its beginning."""
    i = (int(round(beat * SPB * SR)) + np.arange(len(x))) % N
    a = (pan + 1) * np.pi / 4
    np.add.at(bus[name][0], i, x * gain * np.cos(a) * 1.414); np.add.at(bus[name][1], i, x * gain * np.sin(a) * 1.414)
def T(sec): return np.arange(int(sec * SR)) / SR
def adsr(t, hold, a, d, s, r):
    e = np.where(t < a, t / a, s + (1 - s) * np.exp(-(t - a) / d))
    return e * np.where(t > hold, np.exp(-(t - hold) / r), 1) * np.clip((t[-1] - t) / .004, 0, 1)
def saw(f, t, cut, res=0.0, pulse=None, ph=0.0, vib=None):
    """A saw or a pulse, by its harmonics; the filter cut (Hz) may move with time."""
    p = 2 * np.pi * (f * t if vib is None else np.cumsum(f * vib) / SR) + ph; out = np.zeros_like(t)
    top = float(np.max(cut))
    for k in range(1, min(60, int(16000 / f)) + 1):
        if k * f > top * 4: break
        q = k * f / cut; g = 1 / np.sqrt(1 + q ** 6) + res * np.exp(-((q - 1) / .18) ** 2)
        amp = 1 / k if pulse is None else 2 * np.sin(np.pi * k * pulse) / k
        out += amp * g * np.sin(k * p)
    return out * .55
def noise(n, lo, hi):
    s = np.fft.rfft(rng.standard_normal(n)); f = np.fft.rfftfreq(n, 1 / SR)
    s *= 1 / (1 + (lo / np.maximum(f, 1)) ** 4) / (1 + (f / hi) ** 4); x = np.fft.irfft(s, n); return x / np.max(np.abs(x))
# --- drums
t = T(.34); kick = np.sin(2*np.pi*(48*t + 95/26*(1-np.exp(-26*t)))) * np.exp(-t/.13) + .25*noise(len(t),1500,9000)*np.exp(-t/.004)
t = T(.42); gate = np.where(t < .20, 1, np.exp(-(t-.20)/.012))
snare = .55*np.sin(2*np.pi*(185*t+4*(1-np.exp(-40*t))))*np.exp(-t/.07) + .75*noise(len(t),900,9500)*np.exp(-t/.09) + .5*noise(len(t),350,6500)*gate*(1-np.exp(-t/.008))
t = T(.07); hat = noise(len(t),7500,15000)*np.exp(-t/.018)
t = T(.32); ohat = noise(len(t),7000,14500)*np.exp(-t/.09)
t = T(2.6); crash = noise(len(t),3500,13500)*np.exp(-t/.7)
def tom(f):
    t = T(.5); g = np.where(t < .27, 1, np.exp(-(t-.27)/.015))
    return (np.sin(2*np.pi*(f*t + f*.035*(1-np.exp(-18*t))))*np.exp(-t/.2) + .22*noise(len(t),250,3500)*np.exp(-t/.12))*g
toms = [tom(f) for f in (205, 160, 122, 88)]
# --- harmony: a chord a bar
CH = {'Fm':('F#',['F#3','A3','C#4','G#4']), 'D':('D',['F#3','A3','C#4','D4']), 'E':('E',['G#3','B3','C#4','E4']),
      'Bm':('B',['F#3','A3','B3','D4']), 'Cm':('C#',['G#3','B3','C#4','E4']), 'A':('A',['A3','C#4','E4','G#4'])}
A = ['Fm','Fm','D','E','Fm','A','D','E']; B = ['Bm','Cm','D','E','Bm','Cm','D','E']; BR = ['D','E','Fm','Fm','D','E','Bm','Cm']
prog = ['E'] + A + A + B + BR + A + B
INTRO, A1, A2, B1, BRK, A3, B2 = 0, 1, 9, 17, 25, 33, 41
quiet = set(range(BRK, BRK+4))
fills = {A1-1, A2-1, B1-1, BRK-1, BRK+7, A3+7, BARS-1}
low = {'F#':'F#1','D':'D2','E':'E2','B':'B1','C#':'C#2','A':'A1'}
def bassnote(f, dur, bright):
    t = T(dur + .06); cut = 170 + bright * np.exp(-t / .075)
    return (saw(f, t, cut, .5) + .6*np.sin(2*np.pi*f*t)) * adsr(t, dur, .003, .25, .75, .015)
cache = {}
for bar, c in enumerate(prog):
    b0 = bar * 4; root, tones = CH[c]; f = hz(low[root])
    # drums
    if bar not in quiet:
        for b in ((0, 1.5, 2, 3.5) if bar % 2 else (0, 2, 2.5)): put('kick', b0+b, kick, .95)
        for b in (1, 3):
            if not (bar in fills and b == 3): put('drum', b0+b, snare, .62)
        for s in range(16):
            put('drum', b0+s/4, hat, (.17,.07,.12,.07)[s % 4], .25)
        for b in (.5, 2.5): put('drum', b0+b, ohat, .10, -.3)
    elif bar % 2 == 0: put('kick', b0, kick, .7)
    if bar in fills:
        for i, s in enumerate((2, 2.25, 2.5, 2.75, 3, 3.25, 3.5, 3.75)): put('drum', b0+s, toms[i//2], .62 + .03*i, -.6 + .4*(i//2))
    if bar in (0, A1, A2, B1, BRK, A3, B2): put('drum', b0, crash, .22, .15)
    # bass: sixteenths with the octave
    pat = [0,None,0,1, 0,None,1,0, 0,0,None,1, 0,1,0,1]
    for s, o in enumerate(pat):
        if o is None or (bar in quiet and s % 8): continue
        d = .9 if bar in quiet else .20; key = (root, o, d, s % 4 == 0)
        if key not in cache: cache[key] = bassnote(f*2**o, d*SPB if d < .5 else 1.6*SPB, 1500 if key[3] else 950)
        put('bass', b0+s/4, cache[key], .33 if o == 0 else .27)
    # pad: saws a little out of tune, to the sides
    dur = 4*SPB; t = T(dur+.7); env = adsr(t, dur, .22, 2, .85, .22); cut = 700 + 500*np.sin(2*np.pi*(bar % 8 + t/(4*SPB))/8)**2 + (500 if bar >= BRK else 0)
    for n in tones:
        for det, pan in ((-.0045,-.9), (.0038,.9), (.0009,0)):
            put('pad', b0, saw(hz(n)*(1+det), t, cut, ph=rng.uniform(0,6.28)) * env, .115, pan)
    # bells
    if bar < A1 or A2 <= bar < A3 or bar >= B2:
        order = [0,2,1,3,2,3,1,2]
        for s in range(8):
            fb = hz(tones[order[s]])*2; t = T(.9)
            x = np.sin(2*np.pi*fb*t + 2.2*np.exp(-t/.12)*np.sin(2*np.pi*fb*3.5*t) + .6*np.exp(-t/.5)*np.sin(2*np.pi*fb*t))*np.exp(-t/.28)
            put('bell', b0+s/2+(.25 if s % 4 == 3 else 0), x, .21, .55 if s % 2 else -.55)
    # brass
    if B1 <= bar < BRK or bar >= B2 or bar in (A1-1, BRK+7):
        for b, d in ((0,.3),(1.5,.3),(3.25,.2)) if bar % 2 == 0 else ((.5,.3),(2,.55)):
            t = T(d+.25); e = adsr(t, d*SPB*1.4, .012, .3, .7, .06)
            for n in tones[1:]:
                for det, pan in ((-.004,-.5),(.004,.5)): put('stab', b0+b, saw(hz(n)*2*(1+det), t, 900+2600*np.exp(-t/.14))*e, .20, pan)
# --- melody: (note, beats); None is a rest
MA = [(None,.5),('C#5',.5),('F#5',1.5),('E5',.5),('C#5',1), ('A4',.5),('B4',.5),('C#5',2),(None,1),
      (None,.5),('A4',.5),('D5',1),('C#5',.5),('B4',.5),('A4',1), ('B4',1.5),('G#4',.5),('B4',2),
      (None,.5),('C#5',.5),('F#5',1),('G#5',.5),('A5',1.5), ('G#5',.5),('F#5',.5),('E5',1),('C#5',2),
      ('D5',.75),('E5',.75),('F#5',.5),('A5',2), ('G#5',1.5),('E5',.5),('B4',1.5),(None,.5)]
MB = [('F#5',1),('D5',.5),('B4',.5),('F#5',1.5),('E5',.5), ('E5',1),('C#5',.5),('G#4',.5),('E5',2),
      ('A5',1.5),('G#5',.5),('F#5',1),('D5',1), ('G#5',1),('F#5',.5),('E5',.5),('B5',2),
      ('B5',1),('A5',.5),('F#5',.5),('D5',2), ('G#5',1.5),('E5',.5),('C#5',2),
      ('F#5',.5),('A5',.5),('C#6',1),('B5',.5),('A5',.5),('F#5',1), ('G#5',1),('B5',1),('E5',1.5),(None,.5)]
MC = [(None,1),('A4',1),('D5',2), ('B4',3),(None,1), ('C#5',1.5),('G#5',.5),('F#5',2), (None,4),
      ('D5',.75),('F#5',.75),('A5',2.5), ('G#5',1),('B5',1),('E5',2), ('F#5',1),('A5',1),('B5',2), ('C#6',3),(None,1)]
def lead(start, notes, gain, kind):
    b = start*4; prev = None
    assert sum(d for _, d in notes) == 32, sum(d for _, d in notes)
    for n, d in notes:
        if n:
            f = hz(n); t = T(d*SPB*.96+.12); vib = 1 + .0065*np.sin(2*np.pi*5.4*t)*np.clip((t-.22)/.3, 0, 1)
            if prev: vib = vib * (prev/f)**np.exp(-t/.018)
            cut = 1500 + 2600*np.exp(-t/.25); e = adsr(t, d*SPB*.94, .010, .5, .72, .045)
            x = saw(f, t, cut, .15, vib=vib) + .7*saw(f*1.0035, t, cut, pulse=.31, vib=vib)*.6 if kind == 'saw' else 1.3*(np.sin(2*np.pi*np.cumsum(f*vib)/SR + .9*np.exp(-t/.3)*np.sin(2*np.pi*2*f*t)))
            put('lead', b, x*e, gain, .08)
        prev = hz(n) if n else None; b += d
lead(A1, MA, .35, 'saw'); lead(A2, MA, .35, 'saw'); lead(B1, MB, .36, 'saw'); lead(BRK, MC, .32, 'soft'); lead(A3, MA, .36, 'saw'); lead(B2, MB, .37, 'saw')
# --- the room: convolved round and round, so there is no seam
def conv(x, ir): return np.fft.irfft(np.fft.rfft(x, axis=1)*np.fft.rfft(ir, N, axis=1), N, axis=1)
def room(sec, lo, hi, pre):
    n = int(sec*3*SR); d = np.exp(-np.arange(n)/SR/sec*2.3)
    ir = np.stack([np.concatenate([np.zeros(int(pre*SR)), noise(n, lo, hi)*d]) for _ in 'LR']); return ir/np.sqrt((ir**2).sum(1, keepdims=True))
hall = room(1.9, 250, 6500, .028)
def echo(x, beats, fb, k=5):
    out = np.zeros_like(x); y = x
    for i in range(1, k+1): y = y[::-1]; out += np.roll(y, int(round(i*beats*SPB*SR)), axis=1)*fb**i
    return out
def chorus(x):
    i = np.arange(N); out = x.copy()
    for ch, ph in ((0, 0.), (1, np.pi/2)):
        cyc = round(.55*N/SR); out[ch] += .7*np.interp((i - (.011+.0035*np.sin(2*np.pi*cyc*i/N+ph))*SR) % N, np.arange(N+1), np.append(x[ch], x[ch][0]))
    return out*.72
duck = np.ones(N)
for bar in range(BARS):
    if bar in quiet: continue
    for b in range(4):
        i = (int((bar*4+b)*SPB*SR) + np.arange(int(.30*SR))) % N; duck[i] = np.minimum(duck[i], 1 - .38*np.exp(-np.arange(len(i))/SR/.10))
bus['pad'] = chorus(bus['pad'])*duck; bus['bass'] *= .5 + .5*duck; bus['lead'] += .34*echo(bus['lead'], .75, .5); bus['bell'] = chorus(bus['bell']); bus['bell'] += .4*echo(bus['bell'], .75, .55)
send = .34*bus['lead'] + .40*bus['bell'] + .30*bus['pad'] + .22*bus['drum'] + .30*bus['stab']
mix = sum(bus.values()) + .8*conv(send, hall)
S = np.fft.rfft(mix, axis=1); fr = np.fft.rfftfreq(N, 1/SR); S *= 1/(1+(28/np.maximum(fr,.1))**4); mix = np.fft.irfft(S, N, axis=1)
mix = np.tanh(mix/np.percentile(np.abs(mix), 99.7)*.95)*.84
if __name__ == '__main__':
    for k, v in bus.items(): print(f'{k:5} {20*np.log10(np.sqrt((v**2).mean())+1e-9):6.1f} dB')
    step = np.abs(mix[:, 0]-mix[:, -1]).max(); print(f'{N/SR:.1f} s; peak {np.abs(mix).max():.2f}; step at the seam {step:.3f}, the largest elsewhere {np.abs(np.diff(mix)).max():.3f}')
    with wave.open(sys.argv[1], 'wb') as w: w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR); w.writeframes((mix.T*32767).astype('<i2').tobytes())
